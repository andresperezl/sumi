use super::*;

const NS: &str = r#"xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape" xmlns:sodipodi="http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd""#;

fn doc(body: &str) -> String {
    format!(r#"<svg {NS} width="100" height="100" viewBox="0 0 100 100">{body}</svg>"#)
}

fn run(svg: &str, precision: u8, keep_ids: bool) -> String {
    let opts = Options {
        precision,
        keep_ids,
        isolated: false,
    };
    let out = clean(svg, &opts).unwrap();
    assert_eq!(clean(&out, &opts).unwrap(), out, "not idempotent");
    out
}

fn body(b: &str) -> String {
    run(&doc(b), 3, false)
}

#[test]
fn editor_data_goes_and_accessibility_stays() {
    let svg = format!(
        r##"<?xml version="1.0" encoding="UTF-8"?>
<!-- made by hand -->
<svg {NS} xmlns:dc="http://purl.org/dc/elements/1.1/" id="svg1" version="1.1" role="img" aria-labelledby="t d" sodipodi:docname="a.svg" inkscape:version="1.4" width="100.000mm" height="100" viewBox="0.0 0 100.50 100">
  <title id="t">Name</title>
  <desc id="d">Long  text</desc>
  <sodipodi:namedview id="nv"><inkscape:grid/></sodipodi:namedview>
  <metadata><dc:title>x</dc:title></metadata>
  <defs id="defs1"/>
  <g inkscape:groupmode="layer" inkscape:label="L" id="layer1">
    <g id="empty"><g/></g>
    <rect id="r" width="1" height="1" aria-label="box"/>
  </g>
</svg>"##
    );
    let out = run(&svg, 3, false);
    assert_eq!(
        out,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" role=\"img\" aria-labelledby=\"t d\" width=\"100mm\" height=\"100\" viewBox=\"0 0 100.5 100\"><title id=\"t\">Name</title><desc id=\"d\">Long  text</desc><g><rect width=\"1\" height=\"1\" aria-label=\"box\"/></g></svg>\n"
    );
}

#[test]
fn every_reference_form_keeps_its_id() {
    for (reference, id) in [
        (r#"<rect fill="url(#a)"/>"#, "a"),
        (r#"<rect fill="url( '#a' )"/>"#, "a"),
        (r#"<rect style="filter:url(&quot;#a&quot;)"/>"#, "a"),
        (r#"<rect style="fill:u\72l(#a)"/>"#, "a"),
        (r##"<use href="#a"/>"##, "a"),
        (r##"<use xlink:href="#a"/>"##, "a"),
        (r##"<use href=" #a "/>"##, "a"),
        (r##"<text><textPath href="#a">x</textPath></text>"##, "a"),
        (r#"<style>rect { fill: url(#a) }</style>"#, "a"),
        (r#"<style>#a { fill: red }</style>"#, "a"),
        (r#"<style>g #a.cls:hover { fill: red }</style>"#, "a"),
        (r#"<style>#\61 bc{fill:red}</style>"#, "abc"),
        (r#"<style><![CDATA[#a>rect{fill:red}]]></style>"#, "a"),
        (r#"<text style="shape-inside:url(#a)">x</text>"#, "a"),
        (r#"<g aria-labelledby="z a"/>"#, "a"),
        (r#"<g aria-describedby="a"/>"#, "a"),
        (r#"<set attributeName="x" to="1" begin="a.click"/>"#, "a"),
        (
            r#"<set attributeName="x" to="1" begin="2s; a.end+1s"/>"#,
            "a",
        ),
        (r#"<set attributeName="x" to="1" end="a.begin"/>"#, "a"),
        (
            r##"<animateMotion><mpath href="#a"/></animateMotion>"##,
            "a",
        ),
        (
            r##"<animate attributeName="fill" values="url(#a);red"/>"##,
            "a",
        ),
        (r#"<rect fill="url(#my.id)"/>"#, "my.id"),
        (r##"<use href="#caf%C3%A9"/>"##, "café"),
    ] {
        let out = body(&format!(r#"<path id="{id}" d="M0 0"/>{reference}"#));
        assert!(out.contains(&format!("id=\"{id}\"")), "{reference}: {out}");
    }
}

#[test]
fn unreferenced_ids_go_unless_someone_may_look_them_up() {
    let b = r#"<rect id="a" width="1" height="1"/>"#;
    assert!(!body(b).contains("id="));
    assert!(run(&doc(b), 3, true).contains("id=\"a\""));
    for other in [
        "<script>document.getElementById('a')</script>",
        r#"<g onclick="go()"><circle r="1"/></g>"#,
        r#"<style>[id^=a]{fill:red}</style>"#,
        r#"<style>@import url(data:text/css,x);</style>"#,
    ] {
        assert!(body(&format!("{b}{other}")).contains("id=\"a\""), "{other}");
    }
    // sprites are referenced from other documents
    let out = body(r#"<symbol id="icon"><path d="M0 0"/></symbol><view id="v"/>"#);
    assert!(out.contains("id=\"icon\"") && out.contains("id=\"v\""));
}

#[test]
fn references_from_removed_data_do_not_count() {
    let out = body(
        r##"<defs><inkscape:path-effect id="lpe"/></defs><path id="p" d="M0 0" inkscape:path-effect="#lpe" inkscape:connection-start="#p"/>"##,
    );
    assert!(
        !out.contains("id=") && !out.contains("defs") && !out.contains("inkscape"),
        "{out}"
    );
}

#[test]
fn only_truly_empty_groups_go() {
    for keep in [
        r##"<g id="x"/><use href="#x"/>"##,
        r#"<g filter="url(#f)"/>"#,
        r#"<g style="filter:url(#f)"/>"#,
        r#"<g role="img" aria-label="a"/>"#,
        r#"<g><title>t</title></g>"#,
        r#"<switch><g/><rect/></switch>"#,
        r#"<style>g + rect{fill:red}</style><g/><rect/>"#,
        r#"<style>rect:nth-child(2){fill:red}</style><g/><rect/>"#,
    ] {
        assert!(body(keep).contains("<g"), "{keep}: {}", body(keep));
    }
    for gone in [
        r#"<g/>"#,
        r#"<g transform="scale(2)">  <g/> </g>"#,
        r#"<defs> </defs>"#,
        r#"<g clip-path="url(#c)"/><clipPath id="c"><rect/></clipPath>"#,
    ] {
        let out = body(gone);
        assert!(
            !out.contains("<g") && !out.contains("<defs"),
            "{gone}: {out}"
        );
    }
}

#[test]
fn text_data_and_css_are_left_alone() {
    let b = "<style>.a { stroke-width: 1.23456789 }</style><text xml:space=\"preserve\" style=\"font-size:4.23333px\"> a  <tspan> b </tspan>\n c </text><image width=\"1\" height=\"1\" href=\"data:image/png;base64,AAAA#zz\"/><foreignObject width=\"1.23456\" height=\"1\"><p xmlns=\"http://www.w3.org/1999/xhtml\"> x <b>y</b> </p></foreignObject>";
    let out = body(b);
    for keep in [
        ".a { stroke-width: 1.23456789 }",
        "font-size:4.23333px",
        "xml:space=\"preserve\"",
        "> a  <tspan> b </tspan>&#10;",
        "data:image/png;base64,AAAA#zz",
        "<p xmlns=\"http://www.w3.org/1999/xhtml\"> x <b>y</b> </p>",
    ] {
        let keep = keep.replace("&#10;", "\n");
        assert!(out.contains(&keep), "{keep}: {out}");
    }
}

#[test]
fn inkscape_line_roles_stay_where_they_position() {
    let one = body(r#"<text x="1" y="2"><tspan sodipodi:role="line" x="1" y="2">a</tspan></text>"#);
    assert!(!one.contains("sodipodi"), "{one}");
    let two = body(
        r#"<text x="1" y="2"><tspan sodipodi:role="line" x="1" y="2">a</tspan><tspan sodipodi:role="line" x="1" y="9">b</tspan></text>"#,
    );
    assert_eq!(two.matches("sodipodi:role").count(), 1, "{two}");
    assert!(two.contains("xmlns:sodipodi"));
    let stale =
        body(r#"<text x="1" y="2"><tspan sodipodi:role="line" x="5" y="2">a</tspan></text>"#);
    assert!(stale.contains("sodipodi:role"), "{stale}");
}

#[test]
fn geometry_under_noise_filters_is_not_moved() {
    let out = body(
        r#"<filter id="n"><feTurbulence/></filter><g transform="translate(1.23456,0)"><path d="M1.23456 1" transform="scale(1.23456789)" filter="url(#n)"/></g><path d="M1.23456 1"/>"#,
    );
    for want in [
        r#"<g transform="translate(1.23456,0)">"#,
        r#"<path d="M1.23456 1" transform="scale(1.23456789)""#,
        r#"<path d="M1.235 1"/>"#,
    ] {
        assert!(out.contains(want), "{want}: {out}");
    }
}

#[test]
fn numbers_round_by_kind_and_scale() {
    let out = run(
        &doc(
            r##"<rect x="1.23456" y="2.00000" width="0.00001" height="10%" opacity="0.123456789"/><g transform="scale(1000)"><circle cx="0.0123456789" cy="1" r="0.5"/></g><path d="M 1.23456 1 L 2 2" transform="matrix(0.000123456789,0,0,0.000123456789,10.123456,0)"/><linearGradient id="g" x1="0.123456789"><stop offset="0.333333333"/></linearGradient><rect fill="url(#g)"/>"##,
        ),
        2,
        false,
    );
    for want in [
        r#"x="1.23" y="2" width="0.00001" height="10%" opacity="0.123457""#,
        r#"cx="0.01235""#,
        r#"d="M1.23 1 2 2" transform="matrix(.000123457 0 0 .000123457 10.12 0)""#,
        r#"x1="0.123457""#,
        r#"offset="0.333333""#,
    ] {
        assert!(out.contains(want), "{want}: {out}");
    }
}

#[test]
fn content_drawn_magnified_gets_more_decimals() {
    let out = body(
        r##"<defs><path id="p" d="M0.000012345 0"/><symbol id="s" viewBox="0 0 1 1"><circle r="0.1234567"/></symbol></defs><use href="#p" transform="scale(10000)"/><use href="#s" width="90" height="90"/><clipPath id="c" clipPathUnits="objectBoundingBox"><rect width="0.1234567" height="1"/></clipPath><rect clip-path="url(#c)"/>"##,
    );
    for want in [
        r#"d="M.0000123 0""#,
        r#"r="0.12346""#,
        r#"width="0.123457""#,
    ] {
        assert!(out.contains(want), "{want}: {out}");
    }
}

#[test]
fn unreadable_values_stay_as_written() {
    let out = body(
        r#"<path d="M 1.23456 2 nonsense" transform="translate(1.23456" points="1 2 3" x="calc(1px)"/>"#,
    );
    assert!(
        out.contains(
            r#"d="M 1.23456 2 nonsense" transform="translate(1.23456" points="1 2 3" x="calc(1px)""#
        ),
        "{out}"
    );
}

#[test]
fn entities_cdata_and_namespaces_survive() {
    let svg = r#"<?xml version="1.0"?><!DOCTYPE svg [<!ENTITY ns "http://www.w3.org/2000/svg"><!ENTITY c "red">]><?xml-stylesheet href="data:text/css,x" type="text/css"?><s:svg xmlns:s="&ns;" xmlns:my="urn:x" width="1" height="1"><s:rect fill="&c;" my:a="1&#10;2" width="1"/><s:text>a &amp; &lt;b</s:text></s:svg>"#;
    let out = run(svg, 3, false);
    assert!(out.starts_with("<?xml-stylesheet href="), "{out}");
    for want in [
        r#"xmlns:my="urn:x""#,
        r#"xmlns:s="http://www.w3.org/2000/svg""#,
        r#"<s:rect fill="red" my:a="1&#10;2" width="1"/>"#,
        "<s:text>a &amp; &lt;b</s:text></s:svg>",
    ] {
        assert!(out.contains(want), "{want}: {out}");
    }
}

#[test]
fn unused_declarations_go_and_used_prefixes_stay() {
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:svg="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="1" height="1"/>"#;
    assert_eq!(
        run(svg, 3, false),
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"1\" height=\"1\"/>\n"
    );
    let out = body(r#"<set attributeName="xlink:href" to="x"/>"#);
    assert!(out.contains("xmlns:xlink"), "{out}");
}

#[test]
fn absurd_nesting_is_refused_instead_of_overflowing() {
    let deep = |n: usize| doc(&format!("{}{}", "<g>".repeat(n), "</g>".repeat(n)));
    let opts = Options {
        precision: 3,
        keep_ids: false,
        isolated: false,
    };
    // debug frames of the parser and the passes are large: give them a daemon-sized stack
    std::thread::Builder::new()
        .stack_size(8 << 20)
        .spawn(move || {
            assert!(clean(&deep(MAX_DEPTH - 2), &opts).is_ok());
            assert!(clean(&deep(MAX_DEPTH + 2), &opts).is_err());
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn definitions_nothing_can_refer_to_go_with_their_chains() {
    let svg = r##"<defs><linearGradient id="base"><stop offset="0"/></linearGradient><linearGradient id="unused" href="#base"/><rect id="spare" width="1" height="1"/><symbol id="s"><rect width="1" height="1"/></symbol></defs><filter id="f"/><linearGradient id="used"/><rect fill="url(#used)" width="1" height="1"/>"##;
    let out = body(svg);
    for gone in ["base", "<filter", "defs><rect", "spare"] {
        assert!(!out.contains(gone), "{out}");
    }
    assert!(
        out.contains("<symbol id=\"s\">") && out.contains("id=\"used\""),
        "{out}"
    );
    let kept = run(&doc(svg), 3, true);
    assert!(
        kept.contains("\"unused\"") && kept.contains("\"base\""),
        "{kept}"
    );
    let scripted = body(&format!("<script>x()</script>{svg}"));
    assert!(scripted.contains("\"unused\""), "{scripted}");
}

#[test]
fn an_isolated_export_drops_what_the_element_does_not_use() {
    let opts = Options {
        precision: 3,
        keep_ids: false,
        isolated: true,
    };
    let svg = doc(
        r##"<style>/* c */ .a { fill: url(#g) } .b, #gone { fill: url(#h) } circle.a { r: 1 } rect:hover { fill: red }</style><linearGradient id="g"/><linearGradient id="h"/><view id="v" viewBox="0 0 1 1"/><defs><symbol id="s"/></defs><rect class="a" width="1" height="1"/>"##,
    );
    let out = clean(&svg, &opts).unwrap();
    for gone in [".b", "circle", "\"h\"", "<view", "<symbol", "<defs"] {
        assert!(!out.contains(gone), "{gone}: {out}");
    }
    assert!(
        out.contains(".a { fill: url(#g) }")
            && out.contains("rect:hover")
            && out.contains("id=\"g\""),
        "{out}"
    );
    let at_rule =
        doc(r#"<style>@media print { .b { fill: red } }</style><rect width="1" height="1"/>"#);
    assert!(clean(&at_rule, &opts).unwrap().contains(".b"));
}

#[test]
fn near_half_turns_get_finer_numbers_before_their_centre_moves() {
    let out = run(&doc(r#"<path d="M0 0A5 5 0 0 1 9.904 0"/>"#), 2, false);
    assert!(out.contains("9.904"), "{out}");
}

#[test]
fn a_crop_keeps_only_what_it_reaches() {
    let opts = Options {
        precision: 3,
        keep_ids: false,
        isolated: true,
    };
    let svg = doc(
        r##"<defs><symbol id="used"><title>t</title><clipPath id="c1"><rect width="1" height="1"/></clipPath><use href="#leaf" clip-path="url(#c1)"/></symbol><symbol id="leaf"><rect width="1" height="1"/></symbol><symbol id="other"><title>o</title><clipPath id="c2"><rect width="1" height="1"/></clipPath><image clip-path="url(#c2)" href="data:image/png;base64,AAAA"/></symbol><symbol id="loop"><use href="#back"/></symbol><symbol id="back"><use href="#loop"/></symbol></defs><style>#other rect { fill: red }</style><use href="#used"/>"##,
    );
    let out = clean(&svg, &opts).unwrap();
    for kept in ["\"used\"", "\"leaf\"", "\"c1\""] {
        assert!(out.contains(kept), "{kept}: {out}");
    }
    for gone in ["\"other\"", "<image", "\"loop\"", "\"back\""] {
        assert!(!out.contains(gone), "{gone}: {out}");
    }
    let whole = body(
        r##"<defs><symbol id="other"><clipPath id="c"><rect/></clipPath><rect clip-path="url(#c)"/></symbol></defs>"##,
    );
    assert!(
        whole.contains("\"other\"") && whole.contains("\"c\""),
        "{whole}"
    );
}
