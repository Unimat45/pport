//! The running server's state: the port, the hardware and the config file,
//! behind one lock, plus the channel that pushes state updates to clients.

use std::sync::{Arc, Mutex, MutexGuard};

use axum::extract::ws::Utf8Bytes;
use serde_json::Value;
use tokio::sync::broadcast;
use tracing::{error, info};

use crate::config::Store;
use crate::hardware::Output;
use crate::model::{Moment, Port};
use crate::protocol::{self, NextTrigger, Request, Response};

type Clock = Box<dyn Fn() -> Moment + Send + Sync>;

pub struct App {
    inner: Mutex<Inner>,
    updates: broadcast::Sender<Utf8Bytes>,
    clock: Clock,
}

struct Inner {
    port: Port,
    output: Box<dyn Output>,
    store: Store,
}

impl App {
    /// Takes over the port and writes its value to the hardware.
    pub fn new(port: Port, output: Box<dyn Output>, store: Store) -> Arc<Self> {
        Self::with_clock(port, output, store, Box::new(crate::scheduler::local_now))
    }

    /// Same as `new`, with a fake clock (tests).
    pub fn with_clock(
        port: Port,
        output: Box<dyn Output>,
        store: Store,
        clock: Clock,
    ) -> Arc<Self> {
        let (updates, _) = broadcast::channel(64);
        let mut inner = Inner {
            port,
            output,
            store,
        };
        inner.write_output();
        Arc::new(Self {
            inner: Mutex::new(inner),
            updates,
            clock,
        })
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        // A panic while holding the lock leaves the port in a valid state
        // (every change validates before touching it), so keep going.
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// State updates, as ready-to-send JSON.
    pub fn subscribe(&self) -> broadcast::Receiver<Utf8Bytes> {
        self.updates.subscribe()
    }

    pub fn state_json(&self, id: Option<Value>) -> String {
        Response::State {
            id,
            port: &self.lock().port,
        }
        .to_json()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let inner = &mut *self.lock();
        inner.store.save(&inner.port)
    }

    /// Handle one text frame from `who`. Returns the reply meant only for
    /// that client, if any; changes reach everyone through `subscribe`.
    pub fn handle_text(&self, text: &str, who: &str) -> Option<String> {
        let (id, req) = protocol::parse(text);
        match req {
            Ok(req) => {
                let line = req.to_string();
                let (reply, refused) = self.run(req, id);
                match refused {
                    None => info!("{who}: {line}"),
                    Some(why) => info!("{who}: {line} -> refused: {why}"),
                }
                reply
            }
            Err(message) => {
                info!("{who}: bad request: {message}");
                Some(Response::Error { id, message }.to_json())
            }
        }
    }

    /// Like `handle_text`, for an already parsed request.
    pub fn handle(&self, req: Request, id: Option<Value>) -> Option<String> {
        self.run(req, id).0
    }

    /// Returns the reply for the asker, and why the request was refused (if it was).
    fn run(&self, req: Request, id: Option<Value>) -> (Option<String>, Option<String>) {
        let result = match req {
            Request::Show => return (Some(self.state_json(id)), None),
            Request::NextTrigger { pin } => {
                let now = (self.clock)();
                let inner = self.lock();
                return match inner.port.pin(pin) {
                    Ok(p) => (
                        Some(
                            Response::NextTrigger {
                                id,
                                pin,
                                next: p.next_trigger(now).map(|t| NextTrigger {
                                    hour: t.hour,
                                    minute: t.minute,
                                    state: t.state,
                                }),
                            }
                            .to_json(),
                        ),
                        None,
                    ),
                    Err(message) => (
                        Some(
                            Response::Error {
                                id,
                                message: message.clone(),
                            }
                            .to_json(),
                        ),
                        Some(message),
                    ),
                };
            }
            Request::Set { pin, state } => self.change(|p| {
                p.pin_mut(pin)?.state = state;
                Ok(())
            }),
            Request::Toggle { pin } => self.change(|p| {
                let pin = p.pin_mut(pin)?;
                pin.state = !pin.state;
                Ok(())
            }),
            Request::Label { pin, label } => self.change(|p| {
                p.pin_mut(pin)?.set_label(&label);
                Ok(())
            }),
            Request::SetEnabled { pin, enabled } => self.change(|p| {
                p.pin_mut(pin)?.enabled = enabled;
                Ok(())
            }),
            Request::AddTiming { pin, timing } => {
                self.change(|p| p.pin_mut(pin)?.add_timing(timing))
            }
            Request::DeleteTiming { pin, timing } => self.change(|p| {
                if p.pin_mut(pin)?.remove_timing(&timing) {
                    Ok(())
                } else {
                    Err(format!("pin {pin} has no timing {timing}"))
                }
            }),
            Request::SetTimings { pin, timings } => {
                self.change(|p| p.pin_mut(pin)?.set_timings(timings))
            }
            Request::ClearTimings { pin } => self.change(|p| {
                p.pin_mut(pin)?.timings.clear();
                Ok(())
            }),
        };
        match result {
            Ok(()) => (None, None),
            Err(message) => (
                Some(
                    Response::Error {
                        id,
                        message: message.clone(),
                    }
                    .to_json(),
                ),
                Some(message),
            ),
        }
    }

    /// Apply the timings due at `now`. Returns how many fired.
    pub fn run_minute(&self, now: Moment) -> usize {
        let mut hits = 0;
        let _ = self.change_if(|port| {
            for pin in &mut port.pins {
                let due: Vec<_> = pin.due(now).copied().collect();
                for t in due {
                    info!("timer hit for pin {}: {t}", pin.pin);
                    pin.state = t.state;
                    hits += 1;
                }
            }
            Ok(hits > 0)
        });
        hits
    }

    fn change(&self, f: impl FnOnce(&mut Port) -> Result<(), String>) -> Result<(), String> {
        self.change_if(|port| f(port).map(|()| true))
    }

    /// Run `f` on the port. If it returns `Ok(true)`: write the hardware,
    /// save the config and broadcast the new state, all under the lock so
    /// clients see changes in the order they happened. `f` must leave the
    /// port untouched when it fails.
    fn change_if(&self, f: impl FnOnce(&mut Port) -> Result<bool, String>) -> Result<(), String> {
        let mut inner = self.lock();
        if !f(&mut inner.port)? {
            return Ok(());
        }
        inner.write_output();
        let inner = &mut *inner;
        if let Err(e) = inner.store.save(&inner.port) {
            error!(
                "cannot save config to {}: {e}",
                inner.store.path().display()
            );
        }
        let msg = Response::State {
            id: None,
            port: &inner.port,
        }
        .to_json();
        // No receivers just means no client is connected.
        let _ = self.updates.send(msg.into());
        Ok(())
    }
}

impl Inner {
    fn write_output(&mut self) {
        let value = self.port.value();
        if let Err(e) = self.output.write(value) {
            error!("cannot write {value:#010b} to the port: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{MonthDay, Timing};
    use serde_json::json;

    #[derive(Clone, Default)]
    struct Recorder(Arc<Mutex<Vec<u8>>>);
    impl Output for Recorder {
        fn write(&mut self, value: u8) -> std::io::Result<()> {
            self.0.lock().unwrap().push(value);
            Ok(())
        }
    }

    fn setup(now: Moment) -> (Arc<App>, Recorder, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let (store, port, _) = Store::open(&dir.path().join("pport.json"), None).unwrap();
        let rec = Recorder::default();
        let app = App::with_clock(port, Box::new(rec.clone()), store, Box::new(move || now));
        (app, rec, dir)
    }

    fn at(day: u8, month: u8, hour: u8, minute: u8) -> Moment {
        Moment {
            date: MonthDay::new(day, month),
            hour,
            minute,
        }
    }

    fn every_day(hour: u8, minute: u8, state: bool) -> Timing {
        Timing {
            from: MonthDay::new(1, 1),
            to: MonthDay::new(31, 12),
            hour,
            minute,
            state,
        }
    }

    fn reply(app: &App, req: serde_json::Value) -> Option<serde_json::Value> {
        app.handle_text(&req.to_string(), "test")
            .map(|s| serde_json::from_str(&s).unwrap())
    }

    #[test]
    fn changes_write_save_and_broadcast() {
        let (app, rec, dir) = setup(at(1, 1, 12, 0));
        let mut rx = app.subscribe();
        assert_eq!(*rec.0.lock().unwrap(), [0]); // written at startup

        assert_eq!(
            reply(&app, json!({"action":"set","pin":3,"state":true})),
            None
        );
        assert_eq!(reply(&app, json!({"action":"toggle","pin":2})), None);
        assert_eq!(*rec.0.lock().unwrap(), [0, 0b10, 0b11]);

        let first: Value = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
        assert_eq!(first["port"]["pins"][1]["state"], true);
        assert_eq!(first["port"]["pins"][0]["state"], false);
        let second: Value = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
        assert_eq!(second["port"]["pins"][0]["state"], true);

        let saved = std::fs::read_to_string(dir.path().join("pport.json")).unwrap();
        let saved = Port::from_json(&saved).unwrap();
        assert!(saved.pin(2).unwrap().state && saved.pin(3).unwrap().state);
    }

    #[test]
    fn errors_go_to_the_asker_only() {
        let (app, rec, _dir) = setup(at(1, 1, 12, 0));
        let mut rx = app.subscribe();
        let r = reply(&app, json!({"action":"set","pin":12,"state":true,"id":5})).unwrap();
        assert_eq!(r["type"], "error");
        assert_eq!(r["id"], 5);
        let r = reply(
            &app,
            json!({"action":"deleteTiming","pin":2,"timing":every_day(1, 0, true)}),
        )
        .unwrap();
        assert_eq!(r["type"], "error");
        let r = reply(
            &app,
            json!({"action":"addTiming","pin":2,"timing":every_day(30, 0, true)}),
        )
        .unwrap();
        assert_eq!(r["type"], "error");
        assert!(rx.try_recv().is_err());
        assert_eq!(rec.0.lock().unwrap().len(), 1);
    }

    #[test]
    fn show_and_next_trigger_reply_with_id() {
        let (app, _rec, _dir) = setup(at(1, 1, 12, 0));
        let r = reply(&app, json!({"action":"show","id":"s"})).unwrap();
        assert_eq!(r["type"], "state");
        assert_eq!(r["id"], "s");
        assert_eq!(r["port"]["pins"].as_array().unwrap().len(), 8);

        let timings = [every_day(13, 15, true), every_day(8, 0, false)];
        assert_eq!(
            reply(
                &app,
                json!({"action":"setTimings","pin":4,"timings":timings})
            ),
            None
        );
        let r = reply(&app, json!({"action":"nextTrigger","pin":4,"id":1})).unwrap();
        assert_eq!(
            r,
            json!({"type":"nextTrigger","id":1,"pin":4,"next":{"hour":13,"minute":15,"state":true}})
        );
        let r = reply(&app, json!({"action":"nextTrigger","pin":5})).unwrap();
        assert_eq!(r["next"], Value::Null);
    }

    #[test]
    fn timers_fire_in_order_and_broadcast_once() {
        let (app, rec, _dir) = setup(at(1, 1, 12, 0));
        let timings = [
            every_day(8, 0, true),
            every_day(8, 0, false),
            every_day(9, 0, true),
        ];
        reply(
            &app,
            json!({"action":"setTimings","pin":2,"timings":timings}),
        );
        reply(
            &app,
            json!({"action":"setTimings","pin":9,"timings":[every_day(8, 0, true)]}),
        );
        let mut rx = app.subscribe();

        assert_eq!(app.run_minute(at(5, 5, 7, 59)), 0);
        assert!(rx.try_recv().is_err());

        assert_eq!(app.run_minute(at(5, 5, 8, 0)), 3);
        assert_eq!(*rec.0.lock().unwrap().last().unwrap(), 0b1000_0000);
        assert!(rx.try_recv().is_ok());
        assert!(rx.try_recv().is_err());

        assert_eq!(app.run_minute(at(5, 5, 9, 0)), 1);
        assert_eq!(*rec.0.lock().unwrap().last().unwrap(), 0b1000_0001);
    }
}
