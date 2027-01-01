//! Turns the files of `design/` into the Swift and Kotlin sources of the apps.

use std::{
    collections::HashSet,
    error::Error,
    fmt::{self, Write},
    fs,
    marker::PhantomData,
    path::{Path, PathBuf},
};

use kurbo::{BezPath, PathEl, Point, Rect, Shape};
use serde::{
    Deserialize, Deserializer,
    de::{self, MapAccess, Visitor},
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const HEADER: &str = "// Generated from design/ by `cargo run -p dorure-design`. Do not edit.\n";
const APPLE: &str = "apps/apple/DorureKit/Sources/DorureDesign";
const ANDROID: &str = "apps/android/design/src/main";
const KOTLIN: &str = "kotlin/fr/chevro/dorure/design/generated";

/// Every generated file, as its path from the root of the repository and its content.
pub fn outputs(design_dir: &Path) -> Result<Vec<(PathBuf, String)>> {
    let read = |name: &str| {
        fs::read_to_string(design_dir.join(name)).map_err(|error| format!("{name}: {error}"))
    };
    let tokens = Tokens::parse(&read("tokens.json")?).map_err(|e| format!("tokens.json: {e}"))?;
    let icons = Icons::parse(&read("icons.json")?).map_err(|e| format!("icons.json: {e}"))?;
    let emoji = read("emoji.tsv")?;
    check_emoji(&emoji).map_err(|e| format!("emoji.tsv: {e}"))?;
    let licences = [read("THIRD-PARTY.md")?, read("THIRD-PARTY-RUST.md")?]
        .map(|notices| plain_text(&notices))
        .join("\n");

    let apple = Path::new(APPLE);
    let android = Path::new(ANDROID);
    let kotlin = android.join(KOTLIN);
    Ok(vec![
        (apple.join("Generated/Tokens.swift"), tokens.swift()?),
        (apple.join("Generated/PhosphorIcon.swift"), icons.swift()?),
        (apple.join("Resources/emoji.tsv"), emoji.clone()),
        (apple.join("Resources/licences.txt"), licences.clone()),
        (kotlin.join("Tokens.kt"), tokens.kotlin()?),
        (kotlin.join("PhosphorIcon.kt"), icons.kotlin()?),
        (
            android.join("resources/fr/chevro/dorure/design/emoji.tsv"),
            emoji,
        ),
        (
            android.join("resources/fr/chevro/dorure/design/licences.txt"),
            licences,
        ),
    ])
}

/// The notices without Markdown. Each paragraph is one line, so that it wraps on a phone.
// ponytail: it also joins the items of a list, which stays readable. Keep the lines of a fenced
// block when a notice needs them.
fn plain_text(markdown: &str) -> String {
    let mut in_licence = false;
    let mut paragraphs = vec![String::new()];
    for line in markdown.lines() {
        if line.starts_with("```") {
            in_licence = !in_licence;
            continue;
        }
        // The text of a licence can look like Markdown.
        let line = match line.strip_prefix("## ") {
            _ if in_licence => line.to_owned(),
            Some(title) => title.replace('`', ""),
            None if line.starts_with("# ") => continue,
            None => line.replace('`', ""),
        };
        if line.trim().is_empty() {
            paragraphs.push(String::new());
        }
        for word in line.split_whitespace() {
            if let Some(paragraph) = paragraphs.last_mut() {
                if !paragraph.is_empty() {
                    paragraph.push(' ');
                }
                paragraph.push_str(word);
            }
        }
    }
    paragraphs.retain(|paragraph| !paragraph.is_empty());
    paragraphs.join("\n\n") + "\n"
}

/// A JSON object that keeps its order and refuses a name that comes twice.
struct Named<T>(Vec<(String, T)>);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Named<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct Entries<T>(PhantomData<T>);

        impl<'de, T: Deserialize<'de>> Visitor<'de> for Entries<T> {
            type Value = Named<T>;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("an object")
            }

            fn visit_map<A: MapAccess<'de>>(
                self,
                mut map: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let mut entries: Vec<(String, T)> = Vec::new();
                while let Some((name, value)) = map.next_entry::<String, T>()? {
                    if entries.iter().any(|(other, _)| *other == name) {
                        return Err(de::Error::custom(format!("`{name}` exists twice")));
                    }
                    entries.push((name, value));
                }
                Ok(Named(entries))
            }
        }

        deserializer.deserialize_map(Entries(PhantomData))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TokenFile {
    colors: Named<Source>,
    swatches: Named<Source>,
    spacing: Named<f64>,
    radii: Named<f64>,
    text: Named<TextStyle>,
}

/// How `tokens.json` writes a colour.
#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Source {
    /// The name of an entry of `colors`.
    Name(String),
    Tint {
        color: String,
        percent: u32,
    },
    Pair {
        light: String,
        dark: String,
    },
}

/// Light then dark, as 0xAARRGGBB.
type Color = [u32; 2];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TextStyle {
    size: f64,
    line_height: f64,
    weight: u16,
    /// The iOS text style whose Dynamic Type curve the style follows.
    relative_to: String,
}

impl TextStyle {
    fn swift_weight(&self) -> Result<&'static str> {
        Ok(match self.weight {
            400 => "regular",
            500 => "medium",
            600 => "semibold",
            700 => "bold",
            other => return Err(format!("no Swift name for the weight {other}").into()),
        })
    }
}

struct Tokens {
    colors: Vec<(String, Color)>,
    swatches: Vec<(String, Color)>,
    spacing: Vec<(String, f64)>,
    radii: Vec<(String, f64)>,
    text: Vec<(String, TextStyle)>,
}

impl Tokens {
    fn parse(json: &str) -> Result<Self> {
        let file: TokenFile = serde_json::from_str(json)?;
        let palette = &file.colors.0;
        let resolve_all = |entries: &[(String, Source)]| {
            entries
                .iter()
                .map(|(name, source)| {
                    let color =
                        resolve(palette, source, 0).map_err(|e| format!("`{name}`: {e}"))?;
                    Ok((name.clone(), color))
                })
                .collect::<Result<Vec<_>>>()
        };
        let colors = resolve_all(palette)?;
        let swatches = resolve_all(&file.swatches.0)?;

        check_identifiers(names(&colors))?;
        check_identifiers(names(&swatches))?;
        check_identifiers(names(&file.spacing.0))?;
        check_identifiers(names(&file.radii.0))?;
        check_identifiers(names(&file.text.0))?;
        Ok(Self {
            colors,
            swatches,
            spacing: file.spacing.0,
            radii: file.radii.0,
            text: file.text.0,
        })
    }

    fn swift(&self) -> Result<String> {
        let mut out =
            format!("{HEADER}\nimport SwiftUI\n\npublic struct DorureColors: Sendable {{\n");
        for (name, [light, dark]) in &self.colors {
            let name = swift_name(name);
            writeln!(
                out,
                "  public let {name} = Color(light: 0x{light:08X}, dark: 0x{dark:08X})"
            )?;
        }
        out.push_str("}\n\nextension Color {\n  public static let dorure = DorureColors()\n}\n");

        out.push_str(
            "\n/// The colours that a project can have. The raw value is what a project stores.\n",
        );
        out.push_str("public enum SwatchColor: String, CaseIterable, Sendable {\n");
        for (name, _) in &self.swatches {
            writeln!(out, "  case {}", swift_name(name))?;
        }
        out.push_str("\n  public var color: Color {\n    switch self {\n");
        for (name, [light, dark]) in &self.swatches {
            writeln!(
                out,
                "    case .{name}: Color(light: 0x{light:08X}, dark: 0x{dark:08X})"
            )?;
        }
        out.push_str("    }\n  }\n}\n");

        for (title, values) in [("Spacing", &self.spacing), ("Radius", &self.radii)] {
            writeln!(out, "\npublic enum {title} {{")?;
            for (name, value) in values {
                let name = swift_name(name);
                writeln!(out, "  public static let {name}: CGFloat = {value}")?;
            }
            out.push_str("}\n");
        }

        out.push_str(
            "
public struct DorureTextStyle: Sendable {
  public let size: CGFloat
  public let lineHeight: CGFloat
  public let weight: Font.Weight
  /// The system style whose Dynamic Type curve this style follows.
  public let relativeTo: Font.TextStyle

",
        );
        for (name, style) in &self.text {
            writeln!(
                out,
                "  public static let {} = DorureTextStyle(\n    size: {}, lineHeight: {}, weight: .{}, relativeTo: .{})",
                swift_name(name),
                style.size,
                style.line_height,
                style.swift_weight()?,
                style.relative_to
            )?;
        }
        out.push_str("}\n");
        Ok(out)
    }

    fn kotlin(&self) -> Result<String> {
        let mut out = format!(
            "{HEADER}
package fr.chevro.dorure.design

import androidx.compose.runtime.Immutable
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.LineHeightStyle
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

@Immutable
data class DorureColors(
"
        );
        for (name, _) in &self.colors {
            writeln!(out, "    val {}: Color,", kotlin_name(name))?;
        }
        out.push_str(")\n");
        for (theme, index) in [("LightColors", 0), ("DarkColors", 1)] {
            writeln!(out, "\nval {theme} =\n    DorureColors(")?;
            for (name, color) in &self.colors {
                let name = kotlin_name(name);
                writeln!(out, "        {name} = Color(0x{:08X}),", color[index])?;
            }
            out.push_str("    )\n");
        }

        out.push_str("\n/** The colours that a project can have. A project stores the [id]. */\n");
        out.push_str(
            "enum class SwatchColor(val id: String, val light: Color, val dark: Color) {\n",
        );
        for (name, [light, dark]) in &self.swatches {
            writeln!(
                out,
                "    {}(\"{name}\", Color(0x{light:08X}), Color(0x{dark:08X})),",
                pascal(name)
            )?;
        }
        out.push_str(&from_id("SwatchColor"));

        for (title, values) in [("Spacing", &self.spacing), ("Radius", &self.radii)] {
            writeln!(out, "\nobject {title} {{")?;
            for (name, value) in values {
                writeln!(out, "    val {} = {value}.dp", kotlin_name(name))?;
            }
            out.push_str("}\n");
        }

        out.push_str("\nobject DorureTextStyles {\n");
        for (name, style) in &self.text {
            writeln!(
                out,
                "    val {} = style({}.sp, {}.sp, {})",
                kotlin_name(name),
                style.size,
                style.line_height,
                style.weight
            )?;
        }
        out.push_str(
            "
    private fun style(size: TextUnit, lineHeight: TextUnit, weight: Int) =
        TextStyle(
            fontSize = size,
            lineHeight = lineHeight,
            fontWeight = FontWeight(weight),
            // By default, Compose cuts the height of the first and the last line.
            lineHeightStyle =
                LineHeightStyle(LineHeightStyle.Alignment.Center, LineHeightStyle.Trim.None),
        )
}
",
        );
        Ok(out)
    }
}

/// Follows the names until a value. `depth` counts them, and more names than colours is a cycle.
fn resolve(palette: &[(String, Source)], source: &Source, depth: usize) -> Result<Color> {
    let named = |name: &str| {
        if depth > palette.len() {
            return Err(format!("`{name}` refers to itself").into());
        }
        let (_, source) = palette
            .iter()
            .find(|(other, _)| other == name)
            .ok_or_else(|| format!("there is no colour `{name}`"))?;
        resolve(palette, source, depth + 1)
    };
    match source {
        Source::Name(name) => named(name),
        Source::Tint { color, percent } => {
            if *percent > 100 {
                return Err(format!("{percent} is not a percentage").into());
            }
            Ok(named(color)?.map(|argb| {
                let alpha = ((argb >> 24) * percent + 50) / 100;
                alpha << 24 | argb & 0x00FF_FFFF
            }))
        }
        Source::Pair { light, dark } => Ok([hex(light)?, hex(dark)?]),
    }
}

/// Reads `#rrggbb` or `#rrggbbaa` into 0xAARRGGBB.
fn hex(text: &str) -> Result<u32> {
    let digits = text
        .strip_prefix('#')
        .filter(|digits| digits.bytes().all(|b| b.is_ascii_hexdigit()));
    match digits {
        Some(rgb) if rgb.len() == 6 => Ok(0xFF00_0000 | u32::from_str_radix(rgb, 16)?),
        Some(rgba) if rgba.len() == 8 => Ok(u32::from_str_radix(rgba, 16)?.rotate_right(8)),
        _ => Err(format!("`{text}` is not #rrggbb or #rrggbbaa").into()),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Icons {
    categories: Vec<String>,
    icons: Vec<Icon>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Icon {
    name: String,
    category: String,
    path: String,
}

impl Icons {
    /// Reads the icons and converts their paths.
    fn parse(json: &str) -> Result<Self> {
        let mut file: Self = serde_json::from_str(json)?;
        check_identifiers(file.categories.iter().map(String::as_str))?;
        check_identifiers(file.icons.iter().map(|icon| icon.name.as_str()))?;
        for icon in &mut file.icons {
            if !file.categories.contains(&icon.category) {
                return Err(format!("`{}`: no category `{}`", icon.name, icon.category).into());
            }
            icon.path = convert_path(&icon.path).map_err(|e| format!("`{}`: {e}", icon.name))?;
        }
        Ok(file)
    }

    fn swift(&self) -> Result<String> {
        let mut out =
            format!("{HEADER}\npublic enum IconCategory: String, CaseIterable, Sendable {{\n");
        for category in &self.categories {
            writeln!(out, "  case {}", swift_name(category))?;
        }
        out.push_str(
            "}

/// The raw value is the Phosphor name, which is what a project stores.
public enum PhosphorIcon: String, CaseIterable, Sendable {
",
        );
        for Icon { name, .. } in &self.icons {
            let case = swift_name(name);
            if case == *name {
                writeln!(out, "  case {case}")?;
            } else {
                writeln!(out, "  case {case} = \"{name}\"")?;
            }
        }
        out.push_str(
            "
  public var category: IconCategory { data.0 }

  /// An SVG path in a box of 256 by 256, with only absolute M, L, Q, C and Z.
  public var pathData: String { data.1 }

  private var data: (IconCategory, String) {
    switch self {
",
        );
        for icon in &self.icons {
            writeln!(
                out,
                "    case .{}: (.{}, \"{}\")",
                camel(&icon.name),
                camel(&icon.category),
                icon.path
            )?;
        }
        out.push_str("    }\n  }\n}\n");
        Ok(out)
    }

    fn kotlin(&self) -> Result<String> {
        let mut out =
            format!("{HEADER}\npackage fr.chevro.dorure.design\n\nenum class IconCategory {{\n");
        for category in &self.categories {
            writeln!(out, "    {},", pascal(category))?;
        }
        out.push_str(
            "}

/**
 * The [id] is the Phosphor name, which is what a project stores. The [pathData] is an SVG path in a
 * box of 256 by 256, with only absolute M, L, Q, C and Z.
 */
enum class PhosphorIcon(val id: String, val pathData: String, val category: IconCategory) {
",
        );
        for icon in &self.icons {
            writeln!(
                out,
                "    {}(\"{}\", \"{}\", IconCategory.{}),",
                pascal(&icon.name),
                icon.name,
                icon.path,
                pascal(&icon.category)
            )?;
        }
        out.push_str(&from_id("PhosphorIcon"));
        Ok(out)
    }
}

/// The end of a Kotlin enum whose entries have an `id`.
fn from_id(class: &str) -> String {
    format!(
        "    ;

    companion object {{
        private val byId = entries.associateBy {{ it.id }}

        /** Null for an id that a newer client wrote. */
        fun fromId(id: String): {class}? = byId[id]
    }}
}}
"
    )
}

/// Arcs and relative commands become absolute M, L, Q, C and Z, the only ones that the apps read.
fn convert_path(source: &str) -> Result<String> {
    let path = BezPath::from_svg(source)?;
    // kurbo stops at a character that it does not know and returns what it has. A command added
    // at the end shows whether it got there.
    let closed = BezPath::from_svg(&format!("{source}Z"))?;
    if closed.elements().len() == path.elements().len() {
        return Err("the path has an unexpected character".into());
    }
    if path.segments().next().is_none() {
        return Err("the path draws nothing".into());
    }
    let mut out = String::new();
    for element in path.elements() {
        let (command, points): (char, &[Point]) = match element {
            PathEl::MoveTo(a) => ('M', &[*a]),
            PathEl::LineTo(a) => ('L', &[*a]),
            PathEl::QuadTo(a, b) => ('Q', &[*a, *b]),
            PathEl::CurveTo(a, b, c) => ('C', &[*a, *b, *c]),
            PathEl::ClosePath => ('Z', &[]),
        };
        out.push(command);
        for (index, point) in points.iter().enumerate() {
            let space = if index == 0 { "" } else { " " };
            write!(out, "{space}{} {}", round(point.x), round(point.y))?;
        }
    }
    // The arcs of a few Phosphor icons pass the edge by up to 0.27, which nobody can see.
    let bounds = path.bounding_box();
    if !Rect::new(0.0, 0.0, 256.0, 256.0)
        .inflate(0.3, 0.3)
        .contains_rect(bounds)
    {
        return Err("the path leaves the box of 256 by 256".into());
    }
    Ok(out)
}

fn round(value: f64) -> f64 {
    // Adding zero turns -0 into 0.
    (value * 100.0).round() / 100.0 + 0.0
}

fn check_emoji(tsv: &str) -> Result<()> {
    if !tsv.ends_with('\n') {
        return Err("the last line has no end".into());
    }
    let mut seen = HashSet::new();
    for (index, line) in tsv.lines().enumerate() {
        let number = index + 1;
        let fields: Vec<_> = line.split('\t').collect();
        let &[group, emoji, label] = fields.as_slice() else {
            return Err(format!("line {number} does not have three fields").into());
        };
        if [group, emoji, label]
            .iter()
            .any(|field| field.trim().is_empty())
        {
            return Err(format!("line {number} has an empty field").into());
        }
        if !seen.insert(emoji) {
            return Err(format!("line {number}: {emoji} exists twice").into());
        }
    }
    Ok(())
}

fn names<T>(entries: &[(String, T)]) -> impl Iterator<Item = &str> {
    entries.iter().map(|(name, _)| name.as_str())
}

/// The names become identifiers and string literals in both languages, so they hold only letters,
/// digits and single dashes, and no two of them give the same identifier.
fn check_identifiers<'a>(names: impl Iterator<Item = &'a str>) -> Result<()> {
    let mut seen = HashSet::new();
    for name in names {
        let valid = name.starts_with(|c: char| c.is_ascii_lowercase())
            && name
                .split('-')
                .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric()));
        if !valid {
            return Err(format!("`{name}` is not a valid name").into());
        }
        // Two names share the camel case form exactly when they share the Pascal case form.
        if !seen.insert(camel(name)) {
            return Err(format!("`{name}` gives an identifier that exists already").into());
        }
    }
    Ok(())
}

fn pascal(name: &str) -> String {
    let mut out = String::new();
    for part in name.split('-') {
        out.push_str(&part[..1].to_ascii_uppercase());
        out.push_str(&part[1..]);
    }
    out
}

fn camel(name: &str) -> String {
    let pascal = pascal(name);
    pascal[..1].to_ascii_lowercase() + &pascal[1..]
}

/// A declared name. After a dot, a keyword needs no backticks.
fn swift_name(name: &str) -> String {
    escape(camel(name), SWIFT_KEYWORDS)
}

fn kotlin_name(name: &str) -> String {
    escape(camel(name), KOTLIN_KEYWORDS)
}

fn escape(name: String, keywords: &str) -> String {
    if keywords.split(' ').any(|keyword| keyword == name) {
        format!("`{name}`")
    } else {
        name
    }
}

const SWIFT_KEYWORDS: &str = "\
    as associatedtype break case catch class continue default defer deinit do else enum \
    extension fallthrough false fileprivate for func guard if import in init inout internal is \
    let nil operator precedencegroup private protocol public repeat rethrows return self static \
    struct subscript super switch throw throws true try typealias var where while";

/// The hard keywords. The others are valid names.
const KOTLIN_KEYWORDS: &str = "\
    as break class continue do else false for fun if in interface is null object package return \
    super this throw true try typealias typeof val var when while";

#[cfg(test)]
mod tests;
