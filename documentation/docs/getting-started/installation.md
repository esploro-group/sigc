# Installation

There are no prebuilt binaries or packages for sigc yet, so you build it from source. This takes 10 to 30 minutes the first time, depending on the machine.

!!! warning "Pre-release"
    sigc builds and runs, but the backtester does not yet compute what the language describes, so the backtest numbers it prints are not meaningful. See the [status section of the README](https://github.com/esploro-group/sigc#status) and issues [#4](https://github.com/esploro-group/sigc/issues/4) and [#5](https://github.com/esploro-group/sigc/issues/5).

## Prerequisites

- **Rust 1.88 or newer.** Install it with [rustup](https://rustup.rs):

    ```bash
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
    rustc --version   # 1.88.0 or later
    ```

- **A C compiler and CMake.** The daemon's `nng` dependency builds a C library.
- **On Linux, `pkg-config` and the OpenSSL headers**, used by the HTTP and S3 data loaders.

=== "Debian / Ubuntu"

    ```bash
    sudo apt install build-essential cmake pkg-config libssl-dev
    ```

=== "Fedora"

    ```bash
    sudo dnf install gcc cmake pkgconf openssl-devel
    ```

=== "macOS"

    ```bash
    xcode-select --install
    brew install cmake
    ```

=== "Windows"

    CI builds the Windows binary with the MSVC toolchain, but sigc is developed on Linux and macOS. WSL2 with the Debian / Ubuntu steps is the most tested route.

## Build and install

```bash
git clone https://github.com/esploro-group/sigc.git
cd sigc
cargo install --locked --path crates/sigc
```

This puts the `sigc` binary in `~/.cargo/bin`, which rustup adds to your `PATH`. `--locked` builds with the dependency versions in `Cargo.lock`, the ones CI tests.

To build without installing, use `cargo build --release -p sigc`; the binary is then `target/release/sigc`. Build the `sigc` package rather than the whole workspace: a plain `cargo build` at the repository root also builds the Python bindings, which need Python 3.12 or older.

Check that it works, from the repository root:

```bash
sigc --version                                # sigc 0.1.0
sigc compile examples/quickstart.sig          # ✓ Compiled 3 nodes, 1 outputs
sigc compile examples/leaky/future_return.sig # fails: look-ahead bias
```

## Other install routes

- **Prebuilt binaries and `install.sh`.** There are no GitHub releases yet, and `install.sh` asks for asset names the release workflow does not produce, so it cannot work until both are fixed ([#6](https://github.com/esploro-group/sigc/issues/6)).
- **crates.io.** `cargo install sigc` installs version 0.1.0, which is older than this repository and has no MCP server ([#7](https://github.com/esploro-group/sigc/issues/7)). To install the current code without cloning: `cargo install --locked --git https://github.com/esploro-group/sigc sigc`.
- **Docker.** No image is published yet. Build one locally with `docker build -t sigc .`; see [Docker deployment](../production/docker.md).

## Optional: Python bindings

`pysigc` needs Python 3.9 to 3.12 and [maturin](https://www.maturin.rs/). It is not on PyPI yet. From the repository root:

```bash
python3.12 -m venv .venv && . .venv/bin/activate
pip install maturin
maturin develop -m crates/pysigc/Cargo.toml
python -c "import pysigc; print(pysigc.compile(open('examples/quickstart.sig').read()))"
```

See [Python integration](../integrations/python.md).

## Optional: language server and VS Code

```bash
cargo install --locked --path crates/sig_lsp   # installs sigc-lsp
```

The VS Code extension in `editors/vscode` is not on the Marketplace yet, and its packaged `.vsix` currently loads syntax highlighting and snippets only ([#8](https://github.com/esploro-group/sigc/issues/8)). See [IDE setup](ide-setup.md).

## Troubleshooting

**`failed to run custom build command for nng-sys` or `is cmake not installed?`** Install CMake (see the prerequisites above).

**`Could not find openssl via pkg-config` or `failed to run custom build command for openssl-sys`.** Install `pkg-config` and the OpenSSL headers (`libssl-dev` on Debian and Ubuntu, `openssl-devel` on Fedora).

**`the configured Python interpreter version (3.13) is newer than PyO3's maximum supported version (3.12)`** (or 3.14, and so on). You ran `cargo build` for the whole workspace, which includes the Python bindings. Use `cargo build -p sigc` or `cargo build --workspace --exclude pysigc`, or build `pysigc` with maturin against Python 3.12.

**`linker 'cc' not found`.** Install a C toolchain (`build-essential` on Debian and Ubuntu, `gcc` on Fedora, `xcode-select --install` on macOS).

**`sigc: command not found`.** Make sure `~/.cargo/bin` is on your `PATH`, or open a new terminal after installing rustup.

## Next steps

- [Quickstart](quickstart.md): run the bundled example
- [IDE setup](ide-setup.md)
