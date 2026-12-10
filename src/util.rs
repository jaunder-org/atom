use quick_xml::{
    escape::{escape, resolve_predefined_entity},
    events::{attributes::Attribute, Event},
    name::QName,
    Reader, XmlVersion,
};

use crate::error::{Error, XmlError};
use std::borrow::Cow;
use std::io::BufRead;

use jiff::fmt::temporal::DateTimePrinter;

/// Alias of [`jiff::ZonedDateTime`], the type of every Atom date construct.
///
/// Parsed values keep the offset they were written with. The name dates from
/// the earlier chrono `DateTime<FixedOffset>` representation; a value may carry
/// any time zone, but Atom text only ever records its offset.
pub type FixedDateTime = jiff::ZonedDateTime;

pub fn default_fixed_datetime() -> FixedDateTime {
    FixedDateTime::UNIX_EPOCH
}

/// Formats a date as RFC 3339 text, the way Atom documents carry it.
///
/// The offset is always numeric (UTC is `+00:00`), there is no time zone
/// annotation, and fractional seconds take 0, 3, 6 or 9 digits, whichever
/// is the fewest that represent the value exactly.
///
/// ```
/// use atom_syndication::{to_rfc3339, FixedDateTime};
/// use jiff::{civil::date, tz};
///
/// let datetime: FixedDateTime = date(2017, 6, 3)
///     .at(15, 15, 44, 500_000_000)
///     .to_zoned_datetime(tz::offset(-5).to_time_zone())
///     .unwrap();
/// assert_eq!(to_rfc3339(&datetime), "2017-06-03T15:15:44.500-05:00");
/// ```
pub fn to_rfc3339(datetime: &FixedDateTime) -> String {
    auto_si_printer(datetime)
        .timestamp_with_offset_to_string(&datetime.timestamp(), datetime.offset())
}

// Matches chrono's `SecondsFormat::AutoSi`: the fewest of 0, 3, 6 or 9
// fractional digits that represent the value exactly.
fn auto_si_printer(datetime: &FixedDateTime) -> DateTimePrinter {
    let nanosecond = datetime.subsec_nanosecond();
    let precision = if nanosecond == 0 {
        0
    } else if nanosecond % 1_000_000 == 0 {
        3
    } else if nanosecond % 1_000 == 0 {
        6
    } else {
        9
    };
    DateTimePrinter::new().precision(Some(precision))
}

/// Serde representation of a date: an RFC 3339 string in chrono's serde form,
/// with UTC written as `Z`.
#[cfg(feature = "serde")]
pub(crate) mod serde_rfc3339 {
    use super::{auto_si_printer, FixedDateTime};
    use jiff::fmt::temporal::Pieces;
    use jiff::tz::Offset;
    use serde::{Deserialize, Deserializer, Serializer};

    pub(crate) fn format(datetime: &FixedDateTime) -> String {
        let timestamp = datetime.timestamp();
        let printer = auto_si_printer(datetime);
        if datetime.offset() == Offset::UTC {
            printer.timestamp_to_string(&timestamp)
        } else {
            printer.timestamp_with_offset_to_string(&timestamp, datetime.offset())
        }
    }

    pub(crate) fn parse(text: &str) -> Option<FixedDateTime> {
        let pieces = Pieces::parse(text).ok()?;
        let datetime = pieces.date().to_datetime(pieces.time()?);
        let offset = pieces.to_numeric_offset()?;
        datetime.to_zoned_datetime(offset.to_time_zone()).ok()
    }

    fn parse_or_error<E: serde::de::Error>(text: &str) -> Result<FixedDateTime, E> {
        parse(text).ok_or_else(|| E::custom(format_args!("invalid RFC 3339 date: {text}")))
    }

    pub(crate) fn serialize<S: Serializer>(
        datetime: &FixedDateTime,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&format(datetime))
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<FixedDateTime, D::Error> {
        parse_or_error(&String::deserialize(deserializer)?)
    }

    pub(crate) mod option {
        use super::{format, parse_or_error, FixedDateTime};
        use serde::{Deserialize, Deserializer, Serializer};

        pub(crate) fn serialize<S: Serializer>(
            datetime: &Option<FixedDateTime>,
            serializer: S,
        ) -> Result<S::Ok, S::Error> {
            match datetime {
                Some(datetime) => serializer.serialize_some(&format(datetime)),
                None => serializer.serialize_none(),
            }
        }

        pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
            deserializer: D,
        ) -> Result<Option<FixedDateTime>, D::Error> {
            Option::<String>::deserialize(deserializer)?
                .map(|text| parse_or_error(&text))
                .transpose()
        }
    }
}

pub(crate) fn decode<'s, 'r, B: BufRead>(
    bytes: &'s [u8],
    reader: &'r Reader<B>,
) -> Result<Cow<'s, str>, Error> {
    let text = reader.decoder().decode(bytes).map_err(XmlError::new)?;
    Ok(text)
}

pub(crate) fn attr_value<'s, 'r, B: BufRead>(
    attr: &'s Attribute<'s>,
    reader: &'r Reader<B>,
) -> Result<Cow<'s, str>, Error> {
    let value = attr
        .decoded_and_normalized_value(XmlVersion::default(), reader.decoder())
        .map_err(XmlError::new)?;
    Ok(value)
}

pub(crate) fn skip<B: BufRead>(end: QName<'_>, reader: &mut Reader<B>) -> Result<(), Error> {
    reader
        .read_to_end_into(end, &mut Vec::new())
        .map_err(XmlError::new)?;
    Ok(())
}

fn non_empty(string: String) -> Option<String> {
    if !string.is_empty() {
        Some(string)
    } else {
        None
    }
}

pub fn atom_text<B: BufRead>(reader: &mut Reader<B>) -> Result<Option<String>, Error> {
    reader.config_mut().expand_empty_elements = false;

    let mut innerbuf = Vec::new();
    let mut depth = 0;
    let mut result = String::new();

    loop {
        match reader
            .read_event_into(&mut innerbuf)
            .map_err(XmlError::new)?
        {
            Event::Start(start) => {
                depth += 1;
                result.push('<');
                result.push_str(decode(&start, reader)?.as_ref());
                result.push('>');
            }
            Event::End(end) => {
                if depth <= 0 {
                    break;
                }
                depth -= 1;
                result.push_str("</");
                result.push_str(decode(end.name().as_ref(), reader)?.as_ref());
                result.push('>');
            }
            Event::Empty(start) => {
                result.push('<');
                result.push_str(decode(&start, reader)?.as_ref());
                result.push_str("/>");
            }
            Event::CData(text) => {
                result.push_str(decode(&text, reader)?.as_ref());
            }
            Event::Text(text) => {
                let decoded = text.decode().map_err(XmlError::new)?;
                result.push_str(&decoded);
            }
            Event::GeneralRef(gref) => {
                let entity = gref.decode().map_err(XmlError::new)?;
                if let Some(resolved_entity) = resolve_predefined_entity(&entity) {
                    result.push_str(resolved_entity);
                } else if let Some(ch) = gref.resolve_char_ref().map_err(XmlError::new)? {
                    result.push(ch);
                } else {
                    result.push('&');
                    result.push_str(&entity);
                    result.push(';');
                }
            }
            Event::Comment(text) => {
                let decoded = text.decode().map_err(XmlError::new)?;
                result.push_str("<!--");
                result.push_str(&decoded);
                result.push_str("-->");
            }
            Event::Decl(_decl) => {}
            Event::PI(_text) => {}
            Event::DocType(_text) => {}
            Event::Eof => return Err(Error::Eof),
        }

        innerbuf.clear();
    }

    reader.config_mut().expand_empty_elements = true;

    Ok(non_empty(result))
}

pub fn atom_xhtml<B: BufRead>(reader: &mut Reader<B>) -> Result<Option<String>, Error> {
    reader.config_mut().expand_empty_elements = false;

    let mut innerbuf = Vec::new();
    let mut depth = 0;
    let mut result = String::new();

    loop {
        match reader
            .read_event_into(&mut innerbuf)
            .map_err(XmlError::new)?
        {
            Event::Start(start) => {
                depth += 1;
                result.push('<');
                result.push_str(decode(&start, reader)?.as_ref());
                result.push('>');
            }
            Event::End(end) => {
                if depth <= 0 {
                    break;
                }
                depth -= 1;
                result.push_str("</");
                result.push_str(decode(end.name().as_ref(), reader)?.as_ref());
                result.push('>');
            }
            Event::Empty(start) => {
                result.push('<');
                result.push_str(decode(&start, reader)?.as_ref());
                result.push_str("/>");
            }
            Event::CData(text) => {
                result.push_str(escape(decode(&text, reader)?.as_ref()).as_ref());
            }
            Event::Text(text) => {
                let decoded = text.decode().map_err(XmlError::new)?;
                result.push_str(escape(decoded.as_ref()).as_ref());
            }
            Event::GeneralRef(gref) => {
                let entity = gref.decode().map_err(XmlError::new)?;
                result.push('&');
                result.push_str(&entity);
                result.push(';');
            }
            Event::Comment(text) => {
                let decoded = text.decode().map_err(XmlError::new)?;
                result.push_str("<!--");
                result.push_str(&decoded);
                result.push_str("-->");
            }
            Event::Decl(_decl) => {}
            Event::PI(_text) => {}
            Event::DocType(_text) => {}
            Event::Eof => return Err(Error::Eof),
        }

        innerbuf.clear();
    }

    reader.config_mut().expand_empty_elements = true;

    Ok(non_empty(result))
}

pub fn atom_datetime<B: BufRead>(reader: &mut Reader<B>) -> Result<Option<FixedDateTime>, Error> {
    if let Some(datetime_text) = atom_text(reader)? {
        match diligent_date_parser::parse_date(&datetime_text) {
            None => Err(Error::WrongDatetime(datetime_text)),
            Some(datetime) => Ok(Some(datetime)),
        }
    } else {
        Ok(None)
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use crate::error::Error;

    fn read_x(xml: &str) -> Result<Option<String>, Error> {
        let mut reader = Reader::from_reader(xml.as_bytes());
        reader.config_mut().expand_empty_elements = true;
        loop {
            let mut buf = Vec::new();
            match reader.read_event_into(&mut buf).map_err(XmlError::new)? {
                Event::Start(element) => {
                    return match decode(element.name().as_ref(), &reader)? {
                        Cow::Borrowed("text") => atom_text(&mut reader),
                        Cow::Borrowed("raw") => atom_xhtml(&mut reader),
                        _ => Err(Error::InvalidStartTag),
                    }
                }
                Event::Eof => return Err(Error::Eof),
                _ => {}
            }
        }
    }

    #[test]
    fn test_read_text() {
        let xml_fragment = r#"<text>
            Text with ampersand &amp; &lt;tag&gt; and <unescaped-empty-tag />.
        </text>"#;
        assert_eq!(
            read_x(xml_fragment).unwrap().unwrap().trim(),
            "Text with ampersand & <tag> and <unescaped-empty-tag />."
        );
    }

    fn datetime(nanosecond: i32, offset_hours: i8) -> FixedDateTime {
        jiff::civil::date(2017, 6, 3)
            .at(15, 15, 44, nanosecond)
            .to_zoned_datetime(jiff::tz::offset(offset_hours).to_time_zone())
            .unwrap()
    }

    #[test]
    fn rfc3339_writes_utc_as_numeric_offset() {
        assert_eq!(to_rfc3339(&datetime(0, 0)), "2017-06-03T15:15:44+00:00");
    }

    #[test]
    fn rfc3339_keeps_non_utc_offset() {
        assert_eq!(to_rfc3339(&datetime(0, -5)), "2017-06-03T15:15:44-05:00");
    }

    #[test]
    fn rfc3339_fraction_uses_three_six_or_nine_digits() {
        assert_eq!(
            to_rfc3339(&datetime(500_000_000, 0)),
            "2017-06-03T15:15:44.500+00:00"
        );
        assert_eq!(
            to_rfc3339(&datetime(600_732_000, 0)),
            "2017-06-03T15:15:44.600732+00:00"
        );
        assert_eq!(
            to_rfc3339(&datetime(1, 0)),
            "2017-06-03T15:15:44.000000001+00:00"
        );
    }

    #[test]
    fn rfc3339_round_trips_through_the_parser() {
        let original = datetime(125_000_000, 2);
        let reparsed = diligent_date_parser::parse_date(&to_rfc3339(&original)).unwrap();
        assert_eq!(to_rfc3339(&reparsed), to_rfc3339(&original));
    }

    #[cfg(feature = "serde")]
    #[test]
    fn serde_writes_utc_as_z_and_keeps_other_offsets() {
        assert_eq!(
            serde_rfc3339::format(&datetime(0, 0)),
            "2017-06-03T15:15:44Z"
        );
        assert_eq!(
            serde_rfc3339::format(&datetime(500_000_000, -5)),
            "2017-06-03T15:15:44.500-05:00"
        );
    }

    #[cfg(feature = "serde")]
    #[test]
    fn serde_parse_keeps_offset_and_rejects_non_rfc3339() {
        let parsed = serde_rfc3339::parse("2017-06-03T15:15:44.500-05:00").unwrap();
        assert_eq!(to_rfc3339(&parsed), "2017-06-03T15:15:44.500-05:00");
        assert!(serde_rfc3339::parse("Sat, 03 Jun 2017 15:15:44 -0500").is_none());
        assert!(serde_rfc3339::parse("2017-06-03").is_none());
    }

    #[test]
    fn test_read_xhtml() {
        let xml_fragment = r#"<raw>
            <div>a line<br/>&amp; one more</div>
        </raw>"#;
        assert_eq!(
            read_x(xml_fragment).unwrap().unwrap().trim(),
            r#"<div>a line<br/>&amp; one more</div>"#
        );
    }
}
