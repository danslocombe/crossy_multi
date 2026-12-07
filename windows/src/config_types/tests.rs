use super::*;

fn same(a: Color, b: Color) -> bool {
    a.r == b.r && a.g == b.g && a.b == b.b && a.a == b.a
}

#[test]
fn palette_names_are_unique_and_opaque() {
    for (i, (name, color)) in NAMED_COLORS.iter().enumerate() {
        assert_eq!(color.a, 255);
        for (other_name, _) in NAMED_COLORS[..i].iter() {
            assert_ne!(name, other_name);
        }
    }
}

#[test]
fn named_color_parse() {
    assert!(same(try_parse_color("red").unwrap(), crate::RED));
    assert!(same(try_parse_color("WHITE").unwrap(), crate::WHITE));
    assert!(same(try_parse_color("  green  ").unwrap(), crate::GREEN));
    assert!(same(try_parse_color("transparent").unwrap(), TRANSPARENT));
    assert!(same(try_parse_color("RIVER_DARK").unwrap(), crate::RIVER_DARK));
    assert!(same(try_parse_color("wosh").unwrap(), crate::WOSH));
    assert_eq!(named_color_index("sausage"), Some(NAMED_COLORS.len() - 1));
}

#[test]
fn hex_color_parse() {
    assert!(same(try_parse_color("#ffffff").unwrap(), Color { r: 255, g: 255, b: 255, a: 255 }));
    assert!(same(try_parse_color("000000").unwrap(), Color { r: 0, g: 0, b: 0, a: 255 }));
}

#[test]
fn lerp_basic() {
    let c = try_parse_color("lerp(black, white, 0.5)").unwrap();
    assert!(c.r > 100 && c.r < 200);
}

#[test]
fn lerp_nested() {
    let c = try_parse_color("lerp(red, lerp(white, black, 0.0), 1.0)").unwrap();
    assert!(same(c, crate::WHITE));
}

#[test]
fn invalid_returns_err() {
    assert!(try_parse_color("notacolor").is_err());
    assert!(try_parse_color("lerp(red, white)").is_err());
}

#[test]
fn parse_args_single() {
    let mut args = [""];
    let parsed_count = parse_args("one)", &mut args);
    assert_eq!(parsed_count, 1);
    assert_eq!(args[0], "one");
}

#[test]
fn parse_args_simple() {
    let mut args = ["", "", ""];
    let parsed_count = parse_args("one,two,three)", &mut args);
    assert_eq!(parsed_count, 3);
    assert_eq!(args[0], "one");
    assert_eq!(args[1], "two");
    assert_eq!(args[2], "three");
}

#[test]
fn parse_args_complex() {
    let mut args = ["", "", ""];
    let parsed_count = parse_args("one,(a+(b,c)),three)", &mut args);
    assert_eq!(parsed_count, 3);
    assert_eq!(args[0], "one");
    assert_eq!(args[1], "(a+(b,c))");
    assert_eq!(args[2], "three");
}

#[test]
fn parse_args_truncate_max() {
    let mut args = ["", "", ""];
    let parsed_count = parse_args("one,two,three,four", &mut args);
    assert_eq!(parsed_count, 3);
    assert_eq!(args[0], "one");
    assert_eq!(args[1], "two");
    assert_eq!(args[2], "three");
}

#[test]
fn parse_args_end_early() {
    let mut args = ["", "", ""];
    let parsed_count = parse_args("one,two)", &mut args);
    assert_eq!(parsed_count, 2);
    assert_eq!(args[0], "one");
    assert_eq!(args[1], "two");
}

#[test]
fn tokenize_paren_aware_keeps_lerp_intact() {
    let mut args: [&str; 16] = Default::default();
    let count = parse_delimiter("wavy lerp(red, white, 0.5) jitter", &mut args, ' ', false);
    assert_eq!(count, 3);
    assert_eq!(args[0], "wavy");
    assert_eq!(args[1], "lerp(red, white, 0.5)");
    assert_eq!(args[2], "jitter");
}

#[test]
fn tokenize_paren_aware_handles_nested() {
    let mut args: [&str; 16] = Default::default();
    let count = parse_delimiter("lerp(red, lerp(white, black, 0.0), 1.0)", &mut args, ' ', false);
    assert_eq!(count, 1);
    assert_eq!(args[0], "lerp(red, lerp(white, black, 0.0), 1.0)");
}
