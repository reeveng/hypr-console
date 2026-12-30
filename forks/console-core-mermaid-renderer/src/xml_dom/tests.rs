use super::{Document, Node, ParsingOptions};
use std::num::TryFromIntError;
use std::ops::Range;

fn assert_range(actual: Range<usize>, expected: Range<u64>) {
    assert_eq!(u64::try_from(actual.start), Ok(expected.start));
    assert_eq!(u64::try_from(actual.end), Ok(expected.end));
}

fn assert_attributes(actual: Node<'_, '_>, expected: roxmltree::Node<'_, '_>) {
    let Ok(attributes) = expected.attributes();
    assert_eq!(actual.attributes().len(), attributes.len());
    for (attribute, reference) in actual.attributes().zip(attributes) {
        assert_eq!(reference.namespace(), Ok(attribute.namespace()));
        assert_eq!(reference.name(), Ok(attribute.name()));
        assert_eq!(reference.value(), Ok(attribute.value()));
        let Ok(range) = reference.range();
        let Ok(qname) = reference.range_qname();
        let Ok(value) = reference.range_value();
        assert_range(attribute.range(), range);
        assert_range(attribute.range_qname(), qname);
        assert_range(attribute.range_value(), value);
    }
}

fn assert_node(actual: Node<'_, '_>, expected: roxmltree::Node<'_, '_>) {
    let Ok(kind) = expected.node_type();
    let Ok(id) = expected.id();
    let Ok(parent) = expected.parent();
    let Ok(tag) = expected.tag_name();
    let Ok(range) = expected.range();
    let Ok(instruction) = expected.pi();
    let Ok(namespaces) = expected.namespaces();

    assert_eq!(format!("{:?}", actual.node_type()), format!("{kind:?}"));
    assert_eq!(id.get(), Ok(actual.id().get()));
    assert_eq!(
        actual.parent().map(|node| node.id().get()),
        parent.map(|node| {
            let Ok(id) = node.id();
            let Ok(index) = id.get();
            index
        })
    );
    assert_eq!(tag.name(), Ok(actual.tag_name().name()));
    assert_eq!(tag.namespace(), Ok(actual.tag_name().namespace()));
    assert_eq!(expected.text(), Ok(actual.text()));
    assert_eq!(expected.tail(), Ok(actual.tail()));
    assert_range(actual.range(), range);
    assert_eq!(
        actual.pi().map(|pi| (pi.target, pi.value)),
        instruction.map(|pi| (pi.target, pi.value))
    );
    assert!(
        actual
            .namespaces()
            .map(|ns| (ns.name(), ns.uri()))
            .eq(namespaces.map(|ns| {
                let Ok(name) = ns.name();
                let Ok(uri) = ns.uri();
                (name, uri)
            }))
    );
    assert_attributes(actual, expected);
}

fn assert_document(
    actual: &Document<'_>,
    expected: &roxmltree::Document<'_>,
) -> Result<(), TryFromIntError> {
    let Ok(nodes) = expected.descendants();
    assert_eq!(expected.input_text(), Ok(actual.input_text()));
    assert_eq!(actual.descendants().count(), nodes.len());
    for (node, reference) in actual.descendants().zip(nodes) {
        assert_node(node, reference);
        for offset in [node.range().start, node.range().end] {
            let position = actual.text_pos_at(offset);
            let wide_offset = u64::try_from(offset)?;
            let Ok(reference) = expected.text_pos_at(wide_offset);
            assert_eq!((position.row, position.col), (reference.row, reference.col));
        }
    }
    Ok(())
}

#[test]
fn namespace_text_and_source_ranges_match_shared_xml() -> Result<(), TryFromIntError> {
    for text in [
        "<?target value?><!--before--><root xmlns='urn:root' xmlns:p='urn:one' p:key='value' xml:lang='en'><p:child xmlns:p='urn:two' p:key='nested'/><plain xmlns=''>tail</plain></root><!--after-->",
        "<root key='a&#9;b\r\nc &amp; d'>before<![CDATA[<raw>&text]]>&amp;&#x1F600;\r\nafter<empty/>tail</root>",
        "<root>one<![CDATA[two]]><![CDATA[three]]>four<!--gap--><?target value?>five</root>",
    ] {
        let actual = Document::parse(text).unwrap();
        let expected = roxmltree::Document::parse(text).unwrap();
        assert_document(&actual, &expected)?;
    }
    Ok(())
}

#[test]
fn malformed_xml_and_default_dtd_errors_match_shared_xml() {
    for text in [
        "<root><child></root>",
        "<root a='1' a='2'/>",
        "<root xmlns:p='urn:same' xmlns:q='urn:same' p:a='1' q:a='2'/>",
        "<root><unbound:child/></root>",
        "<root>&unknown;</root>",
        "<root><![CDATA[unfinished</root>",
        "<root><!--invalid--comment--></root>",
        "<root><child/>",
        "<root/><extra/>",
        "<!DOCTYPE root [<!ENTITY value 'text'>]><root>&value;</root>",
    ] {
        let actual = Document::parse(text).unwrap_err();
        let expected = roxmltree::Document::parse(text).unwrap_err();
        assert_eq!(format!("{actual:?}"), format!("{expected:?}"), "{text}");
        assert_eq!(actual.to_string(), expected.to_string(), "{text}");
        let Ok(position) = expected.pos();
        assert_eq!(
            (actual.pos().row, actual.pos().col),
            (position.row, position.col),
            "{text}"
        );
    }
}

#[test]
fn admitted_entities_and_existing_limits_match_shared_xml() -> Result<(), TryFromIntError> {
    let text = "<!DOCTYPE root [<!ENTITY word 'owned &amp; normalized'><!ENTITY label '<span>&word;</span>'>]><root key='&word;'>&label;<![CDATA[tail]]></root>";
    let actual = Document::parse_with_options(
        text,
        ParsingOptions {
            allow_dtd: true,
            ..ParsingOptions::default()
        },
    )
    .unwrap();
    let expected = roxmltree::Document::parse_with_options(
        text,
        roxmltree::ParsingOptions {
            dtd: roxmltree::Dtd::Allow,
            ..roxmltree::ParsingOptions::default()
        },
    )
    .unwrap();
    assert_eq!(
        actual.root_element().attribute("key"),
        Some("owned & normalized")
    );
    assert_document(&actual, &expected)?;

    let mut text = String::from("<!DOCTYPE root [<!ENTITY e0 'text'>");
    for depth in 1..=12 {
        text.push_str(&format!("<!ENTITY e{depth} '&e{};'>", depth - 1));
    }
    text.push_str("]><root>&e12;</root>");
    let actual = Document::parse_with_options(
        &text,
        ParsingOptions {
            allow_dtd: true,
            ..ParsingOptions::default()
        },
    )
    .unwrap_err();
    let expected = roxmltree::Document::parse_with_options(
        &text,
        roxmltree::ParsingOptions {
            dtd: roxmltree::Dtd::Allow,
            ..roxmltree::ParsingOptions::default()
        },
    )
    .unwrap_err();
    assert_eq!(format!("{actual:?}"), format!("{expected:?}"));

    let text = "<root><a/><b/></root>";
    let actual = Document::parse_with_options(
        text,
        ParsingOptions {
            nodes_limit: 3,
            ..ParsingOptions::default()
        },
    )
    .unwrap_err();
    let expected = roxmltree::Document::parse_with_options(
        text,
        roxmltree::ParsingOptions {
            nodes_limit: 3,
            ..roxmltree::ParsingOptions::default()
        },
    )
    .unwrap_err();
    assert_eq!(format!("{actual:?}"), format!("{expected:?}"));
    let _: &dyn std::error::Error = &actual;
    Ok(())
}
