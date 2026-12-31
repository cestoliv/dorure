use super::*;

fn error<T>(result: Result<T>) -> String {
    result.err().expect("an error").to_string()
}

fn tokens(colors: &str) -> Result<Tokens> {
    Tokens::parse(&format!(
        r#"{{"colors": {{{colors}}}, "swatches": {{}}, "spacing": {{}}, "radii": {{}}, "text": {{}}}}"#
    ))
}

const SQUARE: &str = "M8,8h16v16h-16Z";

fn icons(entries: &[(&str, &str, &str)]) -> Result<Icons> {
    let icons: Vec<_> = entries
        .iter()
        .map(|(name, category, path)| {
            serde_json::json!({ "name": name, "category": category, "path": path })
        })
        .collect();
    Icons::parse(&serde_json::json!({ "categories": ["work", "ui"], "icons": icons }).to_string())
}

#[test]
fn a_colour_can_name_another_one() {
    let tokens = tokens(
        r##""soft": {"color": "alias", "percent": 15}, "alias": "base",
            "base": {"light": "#010203", "dark": "#0a0b0c80"}"##,
    )
    .unwrap();
    let base = [0xFF01_0203, 0x800A_0B0C];
    assert_eq!(tokens.colors[0].1, [0x2601_0203, 0x130A_0B0C]);
    assert_eq!(tokens.colors[1].1, base);
    assert_eq!(tokens.colors[2].1, base);
}

#[test]
fn a_bad_colour_is_an_error() {
    assert!(error(tokens(r#""a": "b""#)).contains("there is no colour `b`"));
    assert!(error(tokens(r#""a": "b", "b": "a""#)).contains("refers to itself"));
    assert!(error(tokens(r#""a": {"color": "a", "percent": 5}"#)).contains("refers to itself"));
    for value in ["#12345", "123456", "#12345é", "#+12345"] {
        let pair = format!(r##""a": {{"light": "{value}", "dark": "#000000"}}"##);
        assert!(error(tokens(&pair)).contains("is not #rrggbb"), "{value}");
    }
    let white = r##""a": {"light": "#ffffff", "dark": "#ffffff"}"##;
    assert!(error(tokens(&format!("{white}, {white}"))).contains("exists twice"));
}

#[test]
fn a_bad_icon_is_an_error() {
    let one = |category, path| icons(&[("cube", category, path)]);
    assert!(one("work", SQUARE).is_ok());
    assert!(error(one("wrok", SQUARE)).contains("no category `wrok`"));
    for path in [
        "",
        "M8,8",
        "L8,8",
        "M8,8h16v",
        "M8,8h16#v16",
        "M8,8h16v16,,h-16",
    ] {
        assert!(one("work", path).is_err(), "{path}");
    }
    assert!(error(one("work", "M8,8h300v16Z")).contains("leaves the box"));
}

#[test]
fn an_identifier_comes_from_one_name() {
    let pair = |a, b| icons(&[(a, "work", SQUARE), (b, "ui", SQUARE)]);
    assert!(pair("cube", "cube-bold").is_ok());
    assert!(error(pair("cube", "cube")).contains("exists already"));
    assert!(error(pair("dots-3", "dots3")).contains("exists already"));
    for name in ["", "-cube", "cube--bold", "4k", "Cube", "cu\\\"be", "cu be"] {
        assert!(
            error(pair("dog", name)).contains("not a valid name"),
            "{name}"
        );
    }
}

#[test]
fn a_keyword_is_escaped() {
    let icons = icons(&[("repeat", "work", SQUARE), ("export", "work", SQUARE)]).unwrap();
    let swift = icons.swift().unwrap();
    assert!(swift.contains("  case `repeat` = \"repeat\"\n  case export\n"));
    assert!(swift.contains("    case .repeat: (.work, "));
    assert!(icons.kotlin().unwrap().contains("    Repeat(\"repeat\", "));

    let tokens = tokens(r##""object": {"light": "#ffffff", "dark": "#000000"}"##).unwrap();
    assert!(tokens.swift().unwrap().contains("public let object = "));
    let kotlin = tokens.kotlin().unwrap();
    assert!(kotlin.contains("    val `object`: Color,"));
    assert!(kotlin.contains("        `object` = Color(0xFFFFFFFF),"));
}

#[test]
fn a_path_becomes_absolute_and_has_no_arc() {
    assert_eq!(
        convert_path("m8,8h16v16.005l-16,0q1,1,2,2z").unwrap(),
        "M8 8L24 8L24 24.01L8 24.01Q9 25.01 10 26.01Z"
    );
    let circle = convert_path("M10,20a10,10,0,1,1,20,0a10,10,0,1,1-20,0Z").unwrap();
    assert!(circle.starts_with("M10 20C"));
    assert!(!circle.contains(['a', 'A']));
}

#[test]
fn every_icon_keeps_its_shape() {
    let json = include_str!("../../../design/icons.json");
    let sources: Icons = serde_json::from_str(json).unwrap();
    for (source, icon) in sources.icons.iter().zip(Icons::parse(json).unwrap().icons) {
        let before = BezPath::from_svg(&source.path).unwrap();
        let after = BezPath::from_svg(&icon.path).unwrap();
        let (a, b) = (before.bounding_box(), after.bounding_box());
        for (a, b) in [(a.x0, b.x0), (a.y0, b.y0), (a.x1, b.x1), (a.y1, b.y1)] {
            assert!((a - b).abs() < 0.1, "{}", icon.name);
            assert!((-0.3..=256.3).contains(&b), "{}", icon.name);
        }
        // A changed curve can keep the box, but not the area.
        let area = (before.area() - after.area()).abs();
        assert!(area < 5.0, "{}: {area}", icon.name);
    }
}

#[test]
fn a_bad_emoji_line_is_an_error() {
    assert!(check_emoji("food\t🍕\tpizza\nfood\t🍔\thamburger\n").is_ok());
    assert!(error(check_emoji("food\t🍕\n")).contains("three fields"));
    assert!(error(check_emoji("food\t🍕\tpizza\tslice\n")).contains("three fields"));
    assert!(error(check_emoji("food\t\tpizza\n")).contains("empty field"));
    assert!(error(check_emoji("food\t🍕\tpizza\nfood\t🍕\tslice\n")).contains("exists twice"));
    assert!(error(check_emoji("food\t🍕\tpizza")).contains("no end"));
}

#[test]
fn the_notices_lose_their_markdown_and_keep_their_text() {
    let markdown =
        "# Title\n\n## Icons\n\n`a.json` holds\nicons.\n\n```text\nMIT License\n\nCopyright\n```\n";
    assert_eq!(
        plain_text(markdown),
        "Icons\n\na.json holds icons.\n\nMIT License\n\nCopyright\n"
    );
}
