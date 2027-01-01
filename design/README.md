# Design

The Apple and Android apps share these files:

- `tokens.json`: colours, spacing, radii and text styles.
- `icons.json`: the Phosphor icons, with their SVG paths.
- `emoji.tsv`: the emoji of the picker.
- `THIRD-PARTY.md` and `THIRD-PARTY-RUST.md`: the licences that the apps show.

After a change, write the Swift and Kotlin files again and commit them:

```sh
cargo run -p dorure-design
```

A test fails when the generated files are out of date.

## Tokens

A colour is one of these:

- A light and a dark value, as `#rrggbb` or `#rrggbbaa`.
- The name of another entry of `colors`.
- A name with an opacity, as `{ "color": "p2", "percent": 15 }`.

The order of `swatches` is the order in the colour picker. A project stores the
name of a swatch, so do not rename one.

## Icons

The icons come from the npm package `@phosphor-icons/core` 2.1.1. To add one:

1. Find its SVG in `assets/<weight>/<name>.svg` of the package.
2. Add a line to `icons.json`. `name` is the name of the file. It ends with
   `-bold` or `-fill` for these weights. `path` is the `d` attribute.
3. Run the command above.

Each icon exists once. The apps show the categories in the order of
`categories`. The category `ui` holds the icons that only the interface uses, so
the picker does not show it. The interface can also use an icon of another
category.

A project stores the name of its icon, so do not rename or remove one.

## Emoji

Each line of `emoji.tsv` has a group, an emoji and its English label, with tabs
between them. There is no header line.

The list comes from `en/data.json` of the npm package `emojibase-data` 18.0.0. It
holds the base emoji up to Emoji 15.0, in the order of the package. Skin tones,
the `component` group and lone regional indicators are left out.

## Licences

The apps show `THIRD-PARTY.md` and then `THIRD-PARTY-RUST.md`.

- When you add a source to this folder or a library to an app, add its notice to
  `THIRD-PARTY.md`.
- `THIRD-PARTY-RUST.md` has the crates of the core. After a change of `Cargo.lock`, write it again
  with `cargo-about` 0.9.3 (`cargo install cargo-about --version 0.9.3 --locked --features cli`), and
  then run the command above:

  ```sh
  cargo about generate --locked --fail -m crates/core/Cargo.toml -c design/about.toml \
    --features uniffi design/about.hbs -o design/THIRD-PARTY-RUST.md
  ```
