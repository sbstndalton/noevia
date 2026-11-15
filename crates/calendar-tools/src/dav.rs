//! CalDAV (RFC 4791) and CardDAV (RFC 6352) request bodies, and a bounded reader for the
//! `207 Multi-Status` answers to them.
//!
//! Every value put into a body is XML-escaped. The reader refuses a DTD (roxmltree's default),
//! bounds the input size and node count, keeps only the properties of a `200` propstat, and turns
//! every response href into a href relative to the home it was asked about; a response outside
//! that home, or one whose href the tools would refuse, is skipped.

use crate::href;
use crate::ToolError;
use roxmltree::{Document, Node, ParsingOptions};

pub const NS_DAV: &str = "DAV:";
pub const NS_CALDAV: &str = "urn:ietf:params:xml:ns:caldav";
pub const NS_CARDDAV: &str = "urn:ietf:params:xml:ns:carddav";
/// The namespace of `getctag`.
pub const NS_CALENDARSERVER: &str = "http://calendarserver.org/ns/";

/// The largest multistatus body read, in bytes.
pub const MAX_MULTISTATUS_BYTES: usize = 4 * 1024 * 1024;
/// The most XML nodes in one multistatus body.
pub const MAX_XML_NODES: u32 = 200_000;
/// The most responses kept from one multistatus body.
pub const MAX_RESOURCES: usize = 1_000;
/// The longest `getetag` kept, in bytes (a longer one is dropped).
pub const MAX_ETAG_BYTES: usize = 256;
/// The longest `displayname` kept, in characters (a longer one is cut).
pub const MAX_DISPLAY_NAME_CHARS: usize = 200;
/// The most components kept from one `supported-calendar-component-set`.
pub const MAX_COMPONENT_NAMES: usize = 8;

/// XML text escaping for element content and attribute values: `& < > " '` as references;
/// characters XML 1.0 cannot carry (controls other than tab, LF, CR; U+FFFE, U+FFFF) dropped.
pub fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\t' | '\n' | '\r' => out.push(c),
            '\u{FFFE}' | '\u{FFFF}' => {}
            c if c.is_control() && u32::from(c) < 0x20 => {}
            c => out.push(c),
        }
    }
    out
}

const XML_DECLARATION: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n";

/// `PROPFIND` (Depth 1) body for a calendar home: each collection's `resourcetype`,
/// `displayname`, `supported-calendar-component-set`, `getctag` and `getetag`.
pub fn propfind_calendar_home() -> String {
    format!(
        "{XML_DECLARATION}<d:propfind xmlns:d=\"{NS_DAV}\" xmlns:c=\"{NS_CALDAV}\" xmlns:cs=\"{NS_CALENDARSERVER}\">\
<d:prop><d:resourcetype/><d:displayname/><c:supported-calendar-component-set/><cs:getctag/><d:getetag/></d:prop>\
</d:propfind>\n"
    )
}

/// `REPORT` calendar-query body: every `VEVENT` overlapping `start`..`end` (CalDAV time-range,
/// UTC `YYYYMMDDTHHMMSSZ`), with `getetag` and `calendar-data`.
pub fn calendar_query_events(range: &crate::TimeRange) -> String {
    let start = escape(&range.start.ical());
    let end = escape(&range.end.ical());
    format!(
        "{XML_DECLARATION}<c:calendar-query xmlns:d=\"{NS_DAV}\" xmlns:c=\"{NS_CALDAV}\">\
<d:prop><d:getetag/><c:calendar-data/></d:prop>\
<c:filter><c:comp-filter name=\"VCALENDAR\"><c:comp-filter name=\"VEVENT\">\
<c:time-range start=\"{start}\" end=\"{end}\"/>\
</c:comp-filter></c:comp-filter></c:filter>\
</c:calendar-query>\n"
    )
}

/// `REPORT` calendar-query body: every `VTODO`, only those without `COMPLETED` unless
/// `include_done`, with `getetag` and `calendar-data`.
pub fn calendar_query_todos(include_done: bool) -> String {
    let open = if include_done {
        ""
    } else {
        "<c:prop-filter name=\"COMPLETED\"><c:is-not-defined/></c:prop-filter>"
    };
    format!(
        "{XML_DECLARATION}<c:calendar-query xmlns:d=\"{NS_DAV}\" xmlns:c=\"{NS_CALDAV}\">\
<d:prop><d:getetag/><c:calendar-data/></d:prop>\
<c:filter><c:comp-filter name=\"VCALENDAR\"><c:comp-filter name=\"VTODO\">{open}</c:comp-filter></c:comp-filter></c:filter>\
</c:calendar-query>\n"
    )
}

/// `REPORT` addressbook-query body: contacts whose `FN` or `EMAIL` contains `query`
/// (case-insensitive, `anyof`), at most `limit`, with `getetag` and `address-data`.
pub fn addressbook_query(query: &str, limit: usize) -> String {
    let query = escape(query);
    let limit = escape(&limit.to_string());
    let matcher = |name: &str| {
        format!(
            "<card:prop-filter name=\"{name}\"><card:text-match collation=\"i;unicode-casemap\" match-type=\"contains\">{query}</card:text-match></card:prop-filter>"
        )
    };
    let fn_filter = matcher("FN");
    let email_filter = matcher("EMAIL");
    format!(
        "{XML_DECLARATION}<card:addressbook-query xmlns:d=\"{NS_DAV}\" xmlns:card=\"{NS_CARDDAV}\">\
<d:prop><d:getetag/><card:address-data/></d:prop>\
<card:filter test=\"anyof\">{fn_filter}{email_filter}</card:filter>\
<card:limit><card:nresults>{limit}</card:nresults></card:limit>\
</card:addressbook-query>\n"
    )
}

/// One response of a multistatus answer: its href relative to the home, and the properties of
/// its `200` propstat.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Resource {
    /// Relative to the home, percent-encoding as the server wrote it; a collection's ends in `/`.
    pub href: String,
    pub etag: Option<String>,
    pub display_name: Option<String>,
    pub collection: bool,
    pub calendar: bool,
    pub addressbook: bool,
    /// `supported-calendar-component-set` names, uppercase (empty: not given).
    pub components: Vec<String>,
    pub ctag: Option<String>,
    pub calendar_data: Option<String>,
    pub address_data: Option<String>,
}

/// A multistatus answer read: its resources, and whether any were left out for the bound.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Multistatus {
    pub resources: Vec<Resource>,
    pub complete: bool,
}

const UNREADABLE: &str = "The calendar server's answer could not be read.";

fn is(node: Node<'_, '_>, namespace: &str, name: &str) -> bool {
    node.is_element()
        && node.tag_name().namespace() == Some(namespace)
        && node.tag_name().name() == name
}

fn children<'a, 'input>(
    node: Node<'a, 'input>,
    namespace: &'static str,
    name: &'static str,
) -> impl Iterator<Item = Node<'a, 'input>> {
    node.children().filter(move |n| is(*n, namespace, name))
}

/// The text content of an element: its text children joined (CDATA included).
fn text_of(node: Node<'_, '_>) -> String {
    node.children()
        .filter(|n| n.is_text())
        .filter_map(|n| n.text())
        .collect()
}

/// `HTTP/1.1 200 OK` and the like.
fn status_ok(node: Option<Node<'_, '_>>) -> bool {
    node.is_some_and(|n| text_of(n).split_whitespace().nth(1) == Some("200"))
}

fn cut_chars(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

fn read_prop(prop: Node<'_, '_>, resource: &mut Resource) {
    let tag = prop.tag_name();
    match (tag.namespace(), tag.name()) {
        (Some(NS_DAV), "getetag") => {
            let etag = text_of(prop).trim().to_owned();
            if !etag.is_empty() && etag.len() <= MAX_ETAG_BYTES {
                resource.etag = Some(etag);
            }
        }
        (Some(NS_DAV), "displayname") => {
            let name = text_of(prop).trim().to_owned();
            if !name.is_empty() {
                resource.display_name = Some(cut_chars(&name, MAX_DISPLAY_NAME_CHARS));
            }
        }
        (Some(NS_DAV), "resourcetype") => {
            for kind in prop.children().filter(Node::is_element) {
                resource.collection |= is(kind, NS_DAV, "collection");
                resource.calendar |= is(kind, NS_CALDAV, "calendar");
                resource.addressbook |= is(kind, NS_CARDDAV, "addressbook");
            }
        }
        (Some(NS_CALDAV), "supported-calendar-component-set") => {
            for comp in children(prop, NS_CALDAV, "comp") {
                if resource.components.len() >= MAX_COMPONENT_NAMES {
                    break;
                }
                if let Some(name) = comp.attribute("name") {
                    let name = name.trim().to_ascii_uppercase();
                    if !name.is_empty()
                        && name.len() <= 32
                        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                    {
                        resource.components.push(name);
                    }
                }
            }
        }
        (Some(NS_CALENDARSERVER), "getctag") => {
            let ctag = text_of(prop).trim().to_owned();
            if !ctag.is_empty() && ctag.len() <= MAX_ETAG_BYTES {
                resource.ctag = Some(ctag);
            }
        }
        (Some(NS_CALDAV), "calendar-data") => {
            resource.calendar_data = Some(text_of(prop));
        }
        (Some(NS_CARDDAV), "address-data") => {
            resource.address_data = Some(text_of(prop));
        }
        _ => {}
    }
}

/// Read a multistatus answer to a request on (or under) `home`: the home's address, an absolute
/// URL or an absolute path (`/remote.php/dav/calendars/qa-user/`, `/caldav/<principal>/`). The
/// home itself is not listed.
pub fn read_multistatus(body: &str, home: &str) -> Result<Multistatus, ToolError> {
    if body.len() > MAX_MULTISTATUS_BYTES {
        return Err(ToolError::new("The calendar server's answer is too large."));
    }
    let home = href::Home::new(home)
        .ok_or_else(|| ToolError::new("The calendar home address is not usable."))?;
    let options = ParsingOptions {
        allow_dtd: false,
        nodes_limit: MAX_XML_NODES,
        ..ParsingOptions::default()
    };
    let doc =
        Document::parse_with_options(body, options).map_err(|_| ToolError::new(UNREADABLE))?;
    let root = doc.root_element();
    if !is(root, NS_DAV, "multistatus") {
        return Err(ToolError::new(UNREADABLE));
    }
    let mut out = Multistatus {
        resources: Vec::new(),
        complete: true,
    };
    for response in children(root, NS_DAV, "response") {
        let Some(raw) = children(response, NS_DAV, "href").next().map(text_of) else {
            continue;
        };
        let Some(relative) = home.relative(raw.trim()) else {
            continue;
        };
        if out.resources.len() >= MAX_RESOURCES {
            out.complete = false;
            break;
        }
        let mut resource = Resource {
            href: relative,
            ..Resource::default()
        };
        for propstat in children(response, NS_DAV, "propstat") {
            if !status_ok(children(propstat, NS_DAV, "status").next()) {
                continue;
            }
            for prop in children(propstat, NS_DAV, "prop") {
                for p in prop.children().filter(Node::is_element) {
                    read_prop(p, &mut resource);
                }
            }
        }
        if resource.collection && !resource.href.ends_with('/') {
            resource.href.push('/');
        }
        out.resources.push(resource);
    }
    Ok(out)
}
