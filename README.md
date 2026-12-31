# PPORT

Control your linux server's parallel port easily with this
fast and intuitive program

Written in Rust ([axum](https://github.com/tokio-rs/axum) + [tokio](https://tokio.rs)). The server is in [`pportd/`](./pportd), the web interface in [`web-ui/`](./web-ui).

**Take note that this program only works for linux machines!** (It builds and runs anywhere with `--fake-port`, for development.)

## Links

* [Server API](#server-api)
* [Web interface](#web-interface)
* [Installation](#installation)
* [Development](#development)

# Server API
Clients talk to the server with JSON messages over a WebSocket (port 5663). The full description is [here](./API.md).

### Examples

    // Show port state
    {"action": "show"}

    // Turn the first pin (pin 2) on
    {"action": "set", "pin": 2, "state": true}

    // Set the fourth pin's label as "Hello"
    {"action": "label", "pin": 5, "label": "Hello"}

After any change, every connected client receives the whole new state, so all open pages stay in sync.

# Web Interface
The web interface is written in vanilla html and css, but is using Vite and TypeScript, that need to be compiled to run. See [Installation](#installation) to do so.

There are 2 pages available: index and settings.

Index page is prety simple, 8 switches. Just click on a switch to toggle it

The settings page is a bit more complicated. The top is the simpler part, it is pretty much the same as the index page, but you can change the pin label by clicking it. It will save once you click away from the input.

The timings section is where things become weird. You can add a timing by click the + button. In this new timing, you can specify a day and month range you want it to execute, the time it should execute and whether you want to turn on or off this pin. A range can go over New Year (November 15 to January 17). **No changes will be made unless you click the `Save` button.**

# Installation

### Build

Both builds work from Windows or Linux. The server build gives one static binary with no dependencies:

    rustup target add x86_64-unknown-linux-musl
    cd pportd
    cargo build --release --target x86_64-unknown-linux-musl
    # -> pportd/target/x86_64-unknown-linux-musl/release/pportd

    cd web-ui
    bun install      # or npm install
    bun run build    # or npm run build
    # -> web-ui/dist/

### Install on the server

    sudo install -m 755 pportd /usr/local/bin/pportd
    sudo mkdir -p /usr/local/share/pport
    sudo cp -r dist /usr/local/share/pport/web

    # the kernel's parallel port device, at every boot
    echo ppdev | sudo tee /etc/modules-load.d/ppdev.conf
    sudo modprobe ppdev

    sudo install -m 644 pportd.service /etc/systemd/system/pportd.service
    sudo systemctl daemon-reload
    sudo systemctl enable --now pportd

The web UI is then at `http://<server>:5663/`. To serve it with another web server instead, drop `--web-root` from the service. The pages always connect to the WebSocket on port 5663 of the host they were loaded from.

pportd drives the port through the kernel's ppdev interface (`/dev/parport0`, change it with `--device`), so it works with Secure Boot / kernel lockdown and does not need root. The device belongs to the `lp` group. The systemd service runs pportd as a throwaway user that is in that group and nothing else. To run it by hand, use a user in that group (`sudo usermod -aG lp <user>`).

### Options

    --config <file>         JSON config [default: /var/lib/pport/pport.json]
    --legacy-config <file>  config of the old C version, imported once if --config doesn't exist [default: /etc/pport.cfg]
    --device <path>         [default: /dev/parport0]
    --listen <addr:port>    [default: 0.0.0.0:5663]
    --web-root <dir>        also serve the web UI from this folder
    --fake-port             don't touch any hardware

Logs go to stderr (the journal under systemd). `PPORTD_LOG=debug` shows more.

### Upgrading from the C version

Stop the old pportd and start the new one. On its first start, the new one finds no `/var/lib/pport/pport.json`, imports `/etc/pport.cfg` (labels, states, enabled pins and timings) and saves it as JSON. The old file is left as it was, so going back to the C version is always possible.

# Development

    cd pportd
    cargo test
    cargo run -- --fake-port --config pport.json --web-root ../web-ui/dist

`--fake-port` logs the value instead of writing it to a port.

To test the real ppdev code path without a parallel port (WSL, a VM), [`pportd/tools/fake-parport.c`](./pportd/tools/fake-parport.c) creates a fake `/dev/parport0` that answers the same ioctls as the kernel driver and prints every value written. Build and usage are at the top of the file.
