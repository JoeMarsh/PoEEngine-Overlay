//! Apply a confirmed swap only to the local, compressed export. Never edit
//! the user's PoB file or reuse an item ID referenced by another gear set.
use crate::pob_import::decode_pob_to_xml;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use quick_xml::{
    events::{BytesStart, Event},
    Reader,
};
use std::io::Write;

fn attr(tag: &BytesStart<'_>, key: &str) -> Option<String> {
    let a = tag.try_get_attribute(key).ok()??;
    Some(a.value.into_owned())
}

pub fn replace(code: &str, slot: &str, text: &str) -> Option<(String, String)> {
    let mut xml = decode_pob_to_xml(code).ok()?;
    let raw = text.trim().replace('\r', "");
    let raw = if raw.starts_with("Item Class:") {
        raw.split_once('\n')?.1
    } else {
        &raw
    };
    if !raw.starts_with("Rarity: ") || !slot.chars().all(|c| c.is_ascii_alphanumeric() || c == ' ')
    {
        return None;
    }
    let mut reader = Reader::from_str(&xml);
    let mut active = None;
    let mut inside = false;
    let mut insert = None;
    let mut location = None;
    let mut max_id = 0u32;
    loop {
        let start = reader.buffer_position() as usize;
        let ev = reader.read_event().ok()?;
        let end = reader.buffer_position() as usize;
        match ev {
            Event::Start(t) if t.name().as_ref() == "Items" => {
                active = Some(attr(&t, "activeItemSet").unwrap_or_else(|| "1".into()));
            }
            Event::Start(t) if t.name().as_ref() == "Item" && active.is_some() => {
                max_id = max_id.max(attr(&t, "id")?.parse().ok()?);
            }
            Event::Start(t) if t.name().as_ref() == "ItemSet" && active.is_some() => {
                insert.get_or_insert(start);
                inside = active == attr(&t, "id");
            }
            Event::Empty(t)
                if inside && t.name().as_ref() == "Slot" && attr(&t, "name")?.as_str() == slot =>
            {
                if location.is_some() {
                    return None;
                }
                location = Some(start..end);
            }
            Event::End(t) if t.name().as_ref() == "ItemSet" => {
                if inside && location.is_none() {
                    location = Some(start..start);
                }
                inside = false;
            }
            Event::End(t) if t.name().as_ref() == "Items" => break,
            Event::Eof => return None,
            _ => {}
        }
    }
    let id = max_id.checked_add(1)?.to_string();
    let item = quick_xml::escape::escape(raw);
    xml.replace_range(
        location?,
        &format!(r#"<Slot name="{slot}" itemId="{id}" itemPbURL=""/>"#),
    );
    xml.insert_str(insert?, &format!("<Item id=\"{id}\">\n{item}\n</Item>\n"));
    if xml.len() > 4_000_000 {
        return None;
    }
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    encoder.write_all(xml.as_bytes()).ok()?;
    Some((URL_SAFE_NO_PAD.encode(encoder.finish().ok()?), id))
}

#[test]
fn edit_active_set_only() {
    let xml = r#"<PathOfBuilding2><Items activeItemSet="2"><Item id="5">Old</Item><ItemSet id="1"><Slot name="Ring 1" itemId="5"/></ItemSet><ItemSet id="2"><Slot itemId="5" name="Ring 1"/></ItemSet></Items></PathOfBuilding2>"#;
    let (code, id) = replace(
        xml,
        "Ring 1",
        "Item Class: Rings\r\nRarity: Rare\r\nA & B\nGold Ring\n--------\n+20 to maximum Life",
    )
    .unwrap();
    let saved = decode_pob_to_xml(&code).unwrap();
    assert_eq!(id, "6");
    assert!(saved.contains("A &amp; B"));
    assert!(saved.contains(r#"<ItemSet id="1"><Slot name="Ring 1" itemId="5"/>"#));
    assert!(saved.contains(r#"<ItemSet id="2"><Slot name="Ring 1" itemId="6""#));
    assert!(replace(xml, "Ring 1", "broken").is_none());
}
