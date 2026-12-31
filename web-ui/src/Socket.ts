// JSON protocol of pportd, see API.md at the root of the repo.

export type MonthDay = { day: number; month: number };
export type Timing = { from: MonthDay; to: MonthDay; hour: number; minute: number; state: boolean };
export type Pin = { pin: number; enabled: boolean; state: boolean; label: string; timings: Timing[] };
export type Port = { version: number; pins: Pin[] };

type NextTriggerDetail = { pin: number; next: { hour: number; minute: number; state: boolean } | null };

interface ParallelEventMap extends WebSocketEventMap {
    "parallel": CustomEvent<{ parallel: Port }>;
    "parallelError": CustomEvent<string>;
    "nextTrigger": CustomEvent<NextTriggerDetail>;
}

type Request =
    | { action: "show" }
    | { action: "set"; pin: number; state: boolean }
    | { action: "toggle"; pin: number }
    | { action: "label"; pin: number; label: string }
    | { action: "setEnabled"; pin: number; enabled: boolean }
    | { action: "addTiming"; pin: number; timing: Timing }
    | { action: "deleteTiming"; pin: number; timing: Timing }
    | { action: "setTimings"; pin: number; timings: Timing[] }
    | { action: "clearTimings"; pin: number }
    | { action: "nextTrigger"; pin: number };

type Response =
    | { type: "state"; port: Port }
    | ({ type: "nextTrigger" } & NextTriggerDetail)
    | { type: "error"; message: string };

class Socket extends WebSocket {
    constructor(url: string | URL, protocols?: string | string[] | undefined) {
        super(url, protocols);

        this.addEventListener("message", (ev) => {
            let msg: Response;
            try {
                msg = JSON.parse(ev.data as string);
            } catch {
                return;
            }

            switch (msg.type) {
                case "state":
                    this.dispatchEvent(new CustomEvent("parallel", { detail: { parallel: msg.port } }));
                    break;
                case "nextTrigger":
                    this.dispatchEvent(new CustomEvent("nextTrigger", { detail: { pin: msg.pin, next: msg.next } }));
                    break;
                case "error":
                    this.dispatchEvent(new CustomEvent("parallelError", { detail: msg.message }));
                    break;
            }
        });
    }

    override addEventListener<K extends keyof ParallelEventMap>(type: K, listener: (this: WebSocket, ev: ParallelEventMap[K]) => any, options?: boolean | AddEventListenerOptions): void {
        // @ts-expect-error overload
        super.addEventListener(type, listener, options);
    }

    override removeEventListener<K extends keyof ParallelEventMap>(type: K, listener: (this: WebSocket, ev: ParallelEventMap[K]) => any, options?: boolean | AddEventListenerOptions): void {
        // @ts-expect-error overload
        super.removeEventListener(type, listener, options);
    }

    private request(req: Request) {
        this.send(JSON.stringify(req));
    }

    // All pin numbers are the physical ones, 2 to 9.

    public show() {
        this.request({ action: "show" });
    }

    public setPin(pin: number, state: boolean) {
        this.request({ action: "set", pin, state });
    }

    public setLabel(pin: number, label: string) {
        this.request({ action: "label", pin, label });
    }

    public setEnabled(pin: number, enabled: boolean) {
        this.request({ action: "setEnabled", pin, enabled });
    }

    public addTiming(pin: number, timing: Timing) {
        this.request({ action: "addTiming", pin, timing });
    }

    public setTimings(pin: number, timings: Timing[]) {
        this.request({ action: "setTimings", pin, timings });
    }

    public nextTrigger(pin: number) {
        this.request({ action: "nextTrigger", pin });
    }

    public removeTimings(pin: number) {
        this.request({ action: "clearTimings", pin });
    }
}

export default Socket;
