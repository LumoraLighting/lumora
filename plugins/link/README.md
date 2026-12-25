# Ableton Link

Joins the [Ableton Link](https://www.ableton.com/link/) session on your network
and sends its tempo, and the place in its bar of four, to Lumora as the source
`link`. It sends four times a second and at each change of tempo, and only when
at least one other is in the session. It never changes the tempo of the others.

It has only been built on Linux, not on a Mac or Windows.

## Build

Lumora and its checks are built without this plugin. On a Mac you need Rust
and cmake (the compiler comes with the command line tools of Xcode, `xcode-select
--install`). On Linux you also need a C++ compiler and libclang. Then, in this
folder:

    cargo build --release
    cargo test

The tests do not turn Link on.

## Use

Link sends on the network, so the plugin is off until you turn it on. In Lumora:

    plugin link on
    speedmaster 1 sync link

`speedmaster 1 sync hand` takes the speed master back, and `plugin link off`
leaves the session.

The engine takes tempos from 20 to 300 beats per minute. With a faster or slower
session nothing is sent.

## Licence

The crate `rusty_link` and Ableton Link, which it contains, are
GPL-2.0-or-later. Lumora is GPL-3.0-only, so the built program is GPL-3.0.
