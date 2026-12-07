# rinee

A lightweight, open-source editor for Rin documents, with live, in-place rendering:
you write in one surface, and syntax appears only around the caret. Documents
export to PDF, written by rinee's own `rinpdf`, so reports, proposals and
math notes come out ready to share.

rinee is built for documents meant to be read: benchmarks, tool comparisons,
proposals, mathematical notes. Its language, Rin, is Markdown with what those
need: color, numbered math, theorem environments, captioned figures and
tables, cross-references and callouts. The files stay plain text.

rinee runs on macOS (Apple silicon) and Windows. The
[documentation](https://w3lt.github.io/rinee/docs/) covers installing it,
the Rin language and the editor.

## Install

On a Mac, with [Homebrew](https://brew.sh):

```sh
brew install --cask w3lt/chest/rinee
```

The [download page](https://w3lt.github.io/rinee/download/) has the Mac
and Windows downloads, and the steps past the warnings their first launch
shows.

## Building

Requirements: Rust (stable), the `wasm32-unknown-unknown` target, and
[Trunk](https://trunkrs.dev).

```sh
rustup target add wasm32-unknown-unknown
cargo install trunk tauri-cli

cargo tauri dev        # run the app
cargo tauri build      # build an installable bundle
```

Without the Tauri CLI, run `trunk serve` in one terminal and
`cargo run -p rinee` in another.

Export from the command line:

```sh
cargo run --release -p rinee-core --example pdf -- report.rin report.pdf
```

### The website

The site, at [w3lt.github.io/rinee](https://w3lt.github.io/rinee/), is an
[Astro](https://astro.build) project in `website/`, with
[Starlight](https://starlight.astro.build) for the docs. It needs Node 22+
and [pnpm](https://pnpm.io):

```sh
cd website
pnpm install
pnpm dev               # serve it at localhost:4321/rinee/
pnpm build             # build it into website/dist/
```

Every ```` ```rin ```` example in the docs must compile: `cargo test -p
rinee-core --test docs_examples` checks them.

## Layout

| Crate | Role |
|---|---|
| `rinc` | The Rin compiler: reads Rin into a syntax tree that keeps where each part came from. No dependencies. |
| `rinee-core` | Editing operations, live-view renderer and PDF export, on rinc's tree. Pure Rust, no I/O. |
| `rinpdf` | Writes PDFs in the standard PDF fonts from a document model of its own, which rinee-core lowers Rin to. No dependencies. |
| `rinee-ui` (root) | The editing surface: a Leptos app compiled to WebAssembly. |
| `src-tauri` | The desktop app: files, menus, dialogs, export. |
| `website` | The website and its docs (not a crate). |

## Tests

```sh
cargo test --workspace --exclude rinee-ui   # compiler, renderer, export, IPC
trunk build && node e2e/run.mjs             # the editor in headless Chrome
```

The end-to-end tests need Node 22+ and Chrome; set `CHROME` to its path if it
isn't in the default location.

## License

MIT ([LICENSE-MIT](LICENSE-MIT)) or Apache-2.0 ([LICENSE-APACHE](LICENSE-APACHE)), at your option.
