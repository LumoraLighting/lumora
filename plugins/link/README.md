# Ableton Link

Joins the [Ableton Link](https://www.ableton.com/link/) session on your network
and sends its tempo, and the place in its bar of four, to Lumora as the source
`link`. It sends four times a second and at each change of tempo, and only when
at least one other is in the session.

## It can set the tempo of the others

Ableton Link has no way to only listen: whoever joins takes part, and the session
that is oldest gives the tempo. The plugin never sends a tempo to Link, but when
it finds no session it starts its own, at 120 beats per minute. If the plugin is on first
and Live or a DJ app then turns Link on, that program joins Lumora's session and
**its tempo changes to 120**, also while it is playing.

So turn Link on in Live or the DJ app first, and then start the plugin.

- Once on, the plugin starts with Lumora. Type `plugin link off` when you are
  done, or it joins the next time before the DJ app has Link on.
- When all others have left, the plugin keeps the last tempo of the session. A
  program that turns Link on again then takes that tempo. To avoid this, turn
  the plugin off and, when Link is on in that program, on again.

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

Link sends on the network, so the plugin is off until you turn it on. Turn Link
on in Live or the DJ app, and then in Lumora:

    plugin link on
    speedmaster 1 sync link

`speedmaster 1 sync hand` takes the speed master back, and `plugin link off`
leaves the session.

The engine takes tempos from 20 to 300 beats per minute. With a faster or slower
session nothing is sent.

## Licence

The crate `rusty_link` and Ableton Link, which it contains, are
GPL-2.0-or-later. Lumora is GPL-3.0-only, so the built program is GPL-3.0.
