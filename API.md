# Server API

pportd talks JSON over a WebSocket, on port 5663 by default (`--listen`).
Every message is a text frame containing one JSON object. Binary frames
are refused.

Pins always use their physical number on the DB-25 connector, **2 to 9**
(data bits D0 to D7).

## Types

A **timing**: "between `from` and `to` (both included), at `hour:minute`,
set the pin to `state`".

```json
{
  "from": { "day": 15, "month": 11 },
  "to": { "day": 17, "month": 1 },
  "hour": 16,
  "minute": 30,
  "state": true
}
```

- `day` 1-31 (checked against the month; Feb 29 is allowed), `month` 1-12,
  `hour` 0-23, `minute` 0-59.
- A range whose start is after its end wraps around New Year: the example
  above runs every day from November 15 to January 17.
- Timings fire at the start of their minute, local time. Several timings at
  the same minute are applied in their order in the list.

A **pin**:

```json
{
  "pin": 2,
  "enabled": true,
  "state": false,
  "label": "Lumière Noël",
  "timings": [ /* timings, sorted by time of day */ ]
}
```

- `enabled: false` only hides the pin in the web UI. The pin still works.
- `label` is at most 64 characters (longer labels are cut).

The **port** is the whole state, and is also exactly what the config file
contains:

```json
{ "version": 3, "pins": [ /* the 8 pins, 2 to 9 */ ] }
```

## Requests (client to server)

Every request may have an `"id"` (any string or number). It is copied into
the reply, so a client can match replies to requests.

| Request | Effect |
| --- | --- |
| `{"action": "show"}` | Replies with the state. |
| `{"action": "set", "pin": 2, "state": true}` | Turns the pin on or off. |
| `{"action": "toggle", "pin": 2}` | Flips the pin. |
| `{"action": "label", "pin": 2, "label": "Lamp"}` | Renames the pin. |
| `{"action": "setEnabled", "pin": 2, "enabled": false}` | Shows/hides the pin in the UI. |
| `{"action": "addTiming", "pin": 2, "timing": {...}}` | Adds one timing. |
| `{"action": "deleteTiming", "pin": 2, "timing": {...}}` | Removes the first identical timing. |
| `{"action": "setTimings", "pin": 2, "timings": [...]}` | Replaces all the pin's timings. Nothing changes if one of them is invalid. |
| `{"action": "clearTimings", "pin": 2}` | Removes all the pin's timings. |
| `{"action": "nextTrigger", "pin": 2}` | Replies with the next timing that fires today. |

Fields that are not listed here are ignored.

## Replies (server to client)

**State.** Sent to the client that asked for `show`. It is also sent to
**every** connected client after any change, whether it came from a request
or a timing firing. A change that succeeds has no other reply: the new
state is the confirmation.

```json
{ "type": "state", "id": 1, "port": { "version": 3, "pins": [ ... ] } }
```

(`id` only appears in the reply to a `show` that had one.)

**Next trigger.** Sent only to the client that asked. `next` is `null` if
nothing fires for the rest of today.

```json
{ "type": "nextTrigger", "id": 7, "pin": 2, "next": { "hour": 16, "minute": 30, "state": true } }
```

**Error.** Sent only to the client whose request failed. Nothing was changed.

```json
{ "type": "error", "id": 7, "message": "pin must be between 2 and 9, got 12" }
```

## Example session

```
-> {"action":"show"}
<- {"type":"state","port":{"version":3,"pins":[{"pin":2,"enabled":true,"state":false,"label":"Pin 2","timings":[]}, ...]}}
-> {"action":"set","pin":2,"state":true}
<- {"type":"state","port":{"version":3,"pins":[{"pin":2,"enabled":true,"state":true,"label":"Pin 2","timings":[]}, ...]}}
-> {"action":"toggle","pin":12,"id":"a"}
<- {"type":"error","id":"a","message":"pin must be between 2 and 9, got 12"}
```

From a shell, with [websocat](https://github.com/vi/websocat):

    echo '{"action":"toggle","pin":2}' | websocat ws://server:5663/

## Config file

The config file uses the same format as the port above, pretty-printed. It
is rewritten after every change (written to a temp file, then renamed over
the old one).

pportd also reads the binary config files of the old C version (formats
1 and 2). If `--config` doesn't exist, the file at `--legacy-config` is
imported, and it is never modified. If `--config` itself is a legacy file,
it is converted to JSON and a copy of the original is kept as
`<name>.legacy.bak`. A config that can't be read is renamed
`<name>.broken` and pportd starts with the defaults, so a bad file is never
silently overwritten.
