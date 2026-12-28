# Contributing

The development standard of Tiriva: how to work on it, and what we expect from a
change. [ARCHITECTURE.md](ARCHITECTURE.md) explains how the pieces fit together.

## Getting started

Needs Linux, Rust 1.88 or newer and, for the sample app, Python 3.

    git clone https://github.com/jefersonmombach/tiriva
    cd tiriva
    ./run.sh

`run.sh` builds everything and opens the desktop with the apps in `apps/`. While it
runs, follow the errors of the apps in another terminal:

    tail -f ~/.local/state/tiriva/tiriva.log

## Before sending a change

    cargo fmt --all --check
    cargo clippy --workspace --all-targets --locked -- -D warnings
    cargo test --workspace --locked

GitHub runs the same checks on every push and pull request, on the latest Rust and on
the oldest one we support. All of them must pass.

## Principles

**Light first.** Before adding something, ask what it costs when nobody is using it.
An idle app must not use the CPU. A thread that wakes up may read a small file, but
should not start a program each time, unless there is no other way.

**The smallest thing that works.** No options nobody asked for, no layers for a future
that may not come. Repeating three lines is better than the wrong abstraction.

**The kit is the only door.** An app never gets a private path to the desktop. If the
kit is missing something, add it there, for everyone.

**Never lose the user's work.** Do not overwrite, do not delete without asking, and do
not leave half a file behind.

**Say what went wrong.** An error reaches the user in their language, saying what
failed. It never disappears silently, and it never closes the app.

## Code

- **English** for everything: names, comments, tests, commits and documents. Other
  languages live only in `locales/`, and in the `names` and `comments` of manifests.
- **Names** say what a thing is for. `free_name`, not `get_path2`.
- **Comments** explain why, or warn about something surprising. They do not repeat the
  code. Each file starts with a line or two about its purpose, and public items of the
  kit are documented.
- **Errors:** no `unwrap` on anything that depends on the user, a file, another program
  or the system. It is fine where failing would be a bug of ours.
- **Unsafe** is a last resort. Keep it to the smallest block, with a `SAFETY` comment.
- **Rust version:** nothing newer than the `rust-version` in `Cargo.toml`.

### Dependencies

Each one makes the programs bigger and is one more thing to trust. Before adding one:

- can the standard library, or a few lines, do it?
- is it already in `Cargo.lock`?
- can its default features be turned off?
- is its license permissive?

Compare the size of the programs in `target/release` before and after, and mention it
in the pull request if it grew noticeably.

### Threads

- Nothing slow in `update` or `view`: no network, no other programs, no large folders.
- Threads do not touch the state of the app. They leave a result and call
  `Handle::wake`.
- Do not hold a lock while waiting for something.
- A child process must not outlive us by accident. See `follow` in
  `status/src/volume.rs`.

## Interface

- Everything can be done with the keyboard and with the mouse.
- Menus show the shortcut of each entry. Entries that do not apply are disabled, not
  hidden, so that things stay in place.
- Use the shortcuts people know: Ctrl+C, F2, F5, Delete, Esc to leave.
- Color never carries the meaning alone. Pair it with a word or a symbol.
- Symbols must exist in common monospaced fonts and take a single column. No emoji.
- Leave room: translations are often a third longer than English.
- Try it at 80 x 24, and in a narrow window.

## Translations

Every text the user sees goes through `tr`, or `trf` when it has values:

```rust
tr("New folder")
trf("Items: {n}", &[("n", &count)])
```

- The English text is the key. Changing it means changing it in every catalog.
- Write whole sentences with placeholders. Do not glue pieces together, as the order
  of the words changes from one language to another.
- Avoid texts that depend on singular and plural: "Items: 3", not "3 items".
- Pass the text directly to `tr`, not through a variable, or the test will not see it.

Each app has a test, `translations_are_complete`, that fails when a text is missing,
left over, or has different placeholders. New files with texts go on its list.

## Tests

- Test what can break in ways nobody would notice: parsing, file operations, keys,
  selection, layout. Do not test what the compiler already checks.
- Name a test after the behavior: `copying_never_overwrites`.
- A bug fix comes with a test that fails without it.
- Code that reads the system takes the root folder as a parameter, so a test can give
  it a fake one. `status/src/battery.rs` and `files/src/drives.rs` are examples.
- Tests must not need the network, sound, a graphical screen or special permissions.
- They use their own folder under the temporary one, and clean up.

To see an app with made-up hardware, point `TIRIVA_SYSROOT` to a folder with the `sys`
and `proc` files it reads:

    TIRIVA_SYSROOT=/tmp/fake ./run.sh

## Recipes

### A new app

1. Create the crate with `tiriva-kit` as a dependency, and add it to `members` in
   `Cargo.toml`. Take the shared fields from the workspace, as the others do.
2. Implement `App`. Start from `kit/examples/counter.rs`.
3. Add `locales/pt.json` and `locales/es.json`, and the translation test.
4. Add its manifest to `apps/`, with `names`, `comment` and `comments`.
5. Mention it in the README, and in the tables of ARCHITECTURE.md.

An app of your own does not need to be in this repository: a manifest in
`~/.local/share/tiriva/apps/` is enough.

### A new widget, or a new field in one

1. `kit/src/lib.rs`: the type, with defaults for everything optional; a function to
   build it; and a line in the test `handwritten_json_is_accepted`.
2. `desktop/src/window.rs`: its height in `height`, its focus in `focus_key`, its state
   in `set_body`, then `key`, `click` and `draw`. The compiler points to most of them.
3. A test in `window.rs` for how it behaves.
4. Raise `PROTOCOL`, and update the tables of the README.

### A new command or event

1. `kit/src/lib.rs`: the variant and, for a command, a method in `Handle`.
2. `desktop/src/main.rs`: commands are handled in `command`.
3. Raise `PROTOCOL`, and update the README.

### A new language

Copy a file in each `locales/` folder, translate the values, and add it to the
`LOCALES` constant of each program and to `KIT_LOCALES` in the kit. Ask a native
speaker to read it.

## Branches and commits

- `main` always builds and passes the checks.
- One branch for each change, named after it: `file-manager`, `app-finder`.
- One subject for each commit. The title is an order, in up to 72 characters: "Add an
  application finder". The body says why, and what else changed.
- Update the documents in the same change as the code.
- The version follows [semantic versioning](https://semver.org). Until 1.0, a new
  feature raises the second number.

## Pull requests

Say what changes for the user and how you tried it, with a screenshot if it can be
seen. Then check:

- [ ] The three commands above pass.
- [ ] It works with the keyboard, with the mouse, and in a narrow window.
- [ ] Texts are translated, and new behavior has a test.
- [ ] Idle, it uses no CPU.
- [ ] README and ARCHITECTURE.md still tell the truth.

By contributing you agree to license your work under both the
[Apache 2.0](LICENSE-APACHE) and the [MIT](LICENSE-MIT) licenses.
