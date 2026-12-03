//! A document's objects as a designer lists them: where each is, what it
//! is, what it is called and what it binds.

use ljos_edit::{NodePath, Step};
use ljos_ir::KeySeg;
use ljos_syntax::{
    Allocator, GetSpan,
    ast::{LjosBindingValue, LjosImportSource, LjosMember, LjosObject},
};
use serde::Serialize;

/// One object of a document.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Node {
    #[serde(serialize_with = "path_str")]
    pub path: NodePath,
    #[serde(rename = "type")]
    pub ty: String,
    pub id: Option<String>,
    /// Its literal `objectName`, the next most stable name after `id`.
    #[serde(skip)]
    pub object_name: Option<String>,
    pub depth: usize,
    /// Byte range of the object in the text.
    pub start: usize,
    pub end: usize,
    /// One-based line the object starts on.
    pub line: usize,
    pub bindings: Vec<Binding>,
    /// The signals it declares (`signal picked(int index)`), in order.
    #[serde(skip)]
    pub signals: Vec<DeclaredSignal>,
    /// The properties it declares, valued or not: each has a change
    /// signal, `nameChanged`.
    #[serde(skip)]
    pub properties: Vec<String>,
    /// Those of them only the type can write: QML refuses a value from outside.
    #[serde(skip)]
    pub read_only: Vec<String>,
    /// Those of them whose declared type no string can be written to.
    #[serde(skip)]
    pub not_text: Vec<String>,
    /// Those of them of type `color`, which says so with no value too.
    #[serde(skip)]
    pub colours: Vec<String>,
    /// The functions it declares.
    #[serde(skip)]
    pub functions: Vec<String>,
    /// Its place as hot reload names it ([`ljos_ir::ObjectKey`]'s steps): the
    /// most stable step at each level from the root.
    #[serde(skip)]
    pub key: Vec<KeySeg>,
}

fn path_str<S: serde::Serializer>(path: &NodePath, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&path.to_string())
}

/// A binding or a property declaration with a value, as written.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Binding {
    pub name: String,
    pub value: String,
    pub start: usize,
    pub end: usize,
    /// `property` declarations say so: they are part of the object's own
    /// interface, not settings of an inherited one.
    pub declared: bool,
    /// `property alias`: what is written is the target, not a value.
    #[serde(skip)]
    pub alias: bool,
    /// A declaration whose value is an object or a list of them, with its
    /// own members and handles: a value set over it would lose them.
    #[serde(skip)]
    pub holds_objects: bool,
    /// `property color`: its value is a colour whatever is written, a name too.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub colour: bool,
    /// Written as a literal, in any of QML's forms (`'a'`, `.5`, `0x10`):
    /// what is left is an expression, which an edit has no literal to fall
    /// back on.
    #[serde(skip)]
    pub literal: bool,
}

/// A `signal` an object declares, each argument's name and type as
/// written (empty for one written without a type).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeclaredSignal {
    pub name: String,
    pub arguments: Vec<(String, String)>,
}

/// One `import` of a document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Import {
    /// A module by its URI (`QtQuick.Controls`), and the name it is
    /// imported as (`as Controls`).
    Module { uri: String, alias: Option<String> },
    /// A directory or a JavaScript file, as the string names it.
    Path { path: String, alias: Option<String> },
}

/// The imports of `source` in the order written; `None` when it does not
/// parse.
pub fn imports(source: &str) -> Option<Vec<Import>> {
    let allocator = Allocator::default();
    let parsed = ljos_syntax::parse(&allocator, source);
    if !parsed.is_ok() {
        return None;
    }
    let imports = parsed.document.imports.iter().map(|i| {
        let alias = i.alias.as_ref().map(|a| a.name.to_string());
        match &i.source {
            LjosImportSource::Module(name) => Import::Module {
                uri: name.to_string(),
                alias,
            },
            LjosImportSource::Path(path) => Import::Path {
                path: path.trim_matches(['"', '\'']).to_owned(),
                alias,
            },
        }
    });
    Some(imports.collect())
}

/// Whether a member written as an object is a grouped property
/// (`font { }`) rather than an object: a lowercase type name.
pub fn is_group(object: &LjosObject<'_>) -> bool {
    object
        .type_name
        .parts
        .last()
        .and_then(|p| p.chars().next())
        .is_some_and(|c| c.is_ascii_lowercase())
}

/// Whether the objects of a parsed text declare the inline component `name`.
pub fn declares_component(nodes: &[Node], name: &str) -> bool {
    components(nodes).contains(&name)
}

/// The inline components the objects of a parsed text declare, each once.
pub fn components(nodes: &[Node]) -> Vec<&str> {
    let mut names: Vec<&str> = Vec::new();
    for step in nodes.iter().flat_map(|node| &node.path.0) {
        if let Step::Component(name) = step
            && !names.contains(&name.as_str())
        {
            names.push(name);
        }
    }
    names
}

/// The objects of `source`, root first in the order written; `None` when it
/// does not parse.
pub fn outline(source: &str) -> Option<Vec<Node>> {
    let allocator = Allocator::default();
    let parsed = ljos_syntax::parse(&allocator, source);
    if !parsed.is_ok() {
        return None;
    }
    let mut out = Vec::new();
    let mut key = vec![KeySeg::Typed {
        ty: parsed.document.root.type_name.to_string(),
        nth: 0,
    }];
    walk(
        source,
        &parsed.document.root,
        &mut NodePath::root(),
        &mut key,
        &mut out,
    );
    Some(out)
}

fn walk(
    source: &str,
    object: &LjosObject<'_>,
    path: &mut NodePath,
    key: &mut Vec<KeySeg>,
    out: &mut Vec<Node>,
) {
    let mut bindings = Vec::new();
    collect_bindings(source, object, "", &mut bindings);
    let id = bindings
        .iter()
        .find(|b| b.name == "id")
        .map(|b| b.value.clone());
    let object_name = bindings
        .iter()
        .find(|b| b.name == "objectName")
        .and_then(|b| literal_string(&b.value));
    if let Some(last) = key.last_mut() {
        if let Some(id) = &id {
            *last = KeySeg::Id(id.clone());
        } else if let Some(name) = &object_name {
            *last = KeySeg::Named(name.clone());
        }
    }
    out.push(Node {
        path: path.clone(),
        ty: object.type_name.to_string(),
        id,
        object_name,
        depth: path.0.len(),
        start: object.span.start as usize,
        end: object.span.end as usize,
        line: ljos_syntax::position(source, object.span.start).0,
        bindings,
        signals: declared_signals(source, object),
        properties: object
            .members
            .iter()
            .filter_map(|m| match m {
                LjosMember::Property(p) => Some(p.name.name.to_string()),
                _ => None,
            })
            .collect(),
        read_only: object
            .members
            .iter()
            .filter_map(|m| match m {
                LjosMember::Property(p) if p.is_readonly => Some(p.name.name.to_string()),
                _ => None,
            })
            .collect(),
        not_text: object
            .members
            .iter()
            .filter_map(|m| match m {
                LjosMember::Property(p) => {
                    let ty = ljos_syntax::text(source, p.type_name.as_ref()?.span);
                    (!takes_string(ty)).then(|| p.name.name.to_string())
                }
                _ => None,
            })
            .collect(),
        colours: object
            .members
            .iter()
            .filter_map(|m| match m {
                LjosMember::Property(p)
                    if p.type_name
                        .as_ref()
                        .is_some_and(|t| t.name.to_string() == "color") =>
                {
                    Some(p.name.name.to_string())
                }
                _ => None,
            })
            .collect(),
        functions: object
            .members
            .iter()
            .filter_map(|m| match m {
                LjosMember::Function(f) => f.name().map(|n| n.to_string()),
                _ => None,
            })
            .collect(),
        key: key.clone(),
    });
    let mut child = 0;
    // Typed steps count siblings of one type that have neither id nor name.
    let mut typed: Vec<(String, u32)> = Vec::new();
    for member in &object.members {
        let (step, inner) = match member {
            LjosMember::Object(inner) if !is_group(inner) => {
                child += 1;
                (Step::Child(child - 1), inner)
            }
            LjosMember::Binding(b) => match &b.value {
                LjosBindingValue::Object(inner) if !is_group(inner) => {
                    (Step::Value(b.name.to_string()), inner)
                }
                _ => continue,
            },
            LjosMember::Property(p) => match &p.value {
                Some(LjosBindingValue::Object(inner)) => {
                    (Step::Value(p.name.name.to_string()), inner)
                }
                _ => continue,
            },
            LjosMember::InlineComponent(c) => (Step::Component(c.name.name.to_string()), &c.object),
            _ => continue,
        };
        let ty = inner.type_name.to_string();
        let nth = if is_named(source, inner) {
            0
        } else {
            match typed.iter_mut().find(|(t, _)| *t == ty) {
                Some((_, n)) => {
                    *n += 1;
                    *n - 1
                }
                None => {
                    typed.push((ty.clone(), 1));
                    0
                }
            }
        };
        path.0.push(step);
        key.push(KeySeg::Typed { ty, nth });
        walk(source, inner, path, key, out);
        key.pop();
        path.0.pop();
    }
}

fn declared_signals(source: &str, object: &LjosObject<'_>) -> Vec<DeclaredSignal> {
    let typed = |t: &Option<ljos_syntax::ast::LjosTypeName<'_>>| {
        t.as_ref().map_or_else(String::new, |t| {
            ljos_syntax::text(source, t.span).to_owned()
        })
    };
    object
        .members
        .iter()
        .filter_map(|m| match m {
            LjosMember::Signal(s) => Some(DeclaredSignal {
                name: s.name.name.to_string(),
                arguments: s
                    .params
                    .iter()
                    .map(|p| (p.name.name.to_string(), typed(&p.type_name)))
                    .collect(),
            }),
            _ => None,
        })
        .collect()
}

/// Whether an object has an `id` or a literal `objectName`, so that its key
/// step is that name and it does not count among its unnamed siblings.
fn is_named(source: &str, object: &LjosObject<'_>) -> bool {
    object.members.iter().any(|m| match m {
        LjosMember::Binding(b) => {
            let name = b.name.to_string();
            name == "id"
                || (name == "objectName"
                    && matches!(&b.value, LjosBindingValue::Expression(e)
                        if literal_string(ljos_syntax::text(source, e.span())).is_some()))
        }
        _ => false,
    })
}

/// Whether a string can be written to a property declared with this type, by
/// QML's name or a type dump's. Every value type qml6 loads a string for takes
/// one (`"red"`, `"1,2"`, `"1x2"`, a date, a font), as an enum takes a value's
/// name, so only those that refuse one are listed. An object type refuses one
/// too, but its name reads like an enum's, so it is still offered.
pub fn takes_string(ty: &str) -> bool {
    let refuses = matches!(
        ty,
        "int"
            | "uint"
            | "qint32"
            | "quint32"
            | "qlonglong"
            | "qulonglong"
            | "real"
            | "qreal"
            | "double"
            | "float"
            | "bool"
            | "matrix4x4"
            | "QMatrix4x4"
    );
    !(refuses || ty.starts_with("list<") || ty.starts_with("QQmlListProperty") || ty.ends_with('*'))
}

/// What the object starting at `start` holds that no `Node` says and that is
/// more than where it sits: its lists of objects, such as `states`, its objects
/// that act on a property of it, and its enums.
pub fn more_than_a_place(source: &str, start: usize) -> Vec<String> {
    let allocator = Allocator::default();
    let parsed = ljos_syntax::parse(&allocator, source);
    let Some(object) = object_at(&parsed.document.root, start) else {
        return Vec::new();
    };
    object
        .members
        .iter()
        .filter_map(|m| match m {
            LjosMember::Binding(b) if matches!(b.value, LjosBindingValue::Objects(_)) => {
                Some(b.name.to_string())
            }
            LjosMember::Object(o) => o.on.as_ref().map(|on| format!("{} on {on}", o.type_name)),
            LjosMember::Enum(e) => Some(format!("enum {}", e.name.name)),
            _ => None,
        })
        .collect()
}

/// Where the x, y and anchors of the object starting at `start` are written,
/// whichever way, each member whole, in order. They say where it sits in its
/// parent, not what it is.
pub fn place_members(source: &str, start: usize) -> Vec<std::ops::Range<usize>> {
    let allocator = Allocator::default();
    let parsed = ljos_syntax::parse(&allocator, source);
    let Some(object) = object_at(&parsed.document.root, start) else {
        return Vec::new();
    };
    let places = |name: &str| {
        name == "x" || name == "y" || name == "anchors" || name.starts_with("anchors.")
    };
    object
        .members
        .iter()
        .filter_map(|member| match member {
            LjosMember::Binding(b) if places(&b.name.to_string()) => Some(b.span),
            LjosMember::Object(inner)
                if is_group(inner) && places(&inner.type_name.to_string()) =>
            {
                Some(inner.span)
            }
            _ => None,
        })
        .map(|span| span.start as usize..span.end as usize)
        .collect()
}

/// What kind of member of its object's API a [`Member`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MemberKind {
    Property,
    Signal,
    Function,
    /// A signal handler, `onClicked: ...`.
    Handler,
}

/// One member an object declares or handles: its API as a designer edits
/// it. Plain bindings are not members; they are its `bindings`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, schemars::JsonSchema)]
pub struct Member {
    pub kind: MemberKind,
    pub name: String,
    /// A property's type as written (`string`, `list<Contribution>`, `alias`).
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub ty: Option<String>,
    /// A property's default, a handler's or function's body, as written.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// A signal's or function's parameters as written, without parentheses.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub params: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    #[schemars(default)]
    pub readonly: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    #[schemars(default)]
    pub required: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    #[schemars(default)]
    pub default: bool,
    /// Its byte range: the member whole, as written.
    pub start: usize,
    pub end: usize,
}

/// Whether `name` is a signal handler's: `on` and a capital.
pub fn is_handler(name: &str) -> bool {
    name.strip_prefix("on")
        .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_uppercase()))
}

/// The properties, signals, functions and handlers the object starting at
/// `start` writes, in order.
pub fn members(source: &str, start: usize) -> Vec<Member> {
    let allocator = Allocator::default();
    let parsed = ljos_syntax::parse(&allocator, source);
    let Some(object) = object_at(&parsed.document.root, start) else {
        return Vec::new();
    };
    let value_text = |value: &LjosBindingValue<'_>| match value {
        LjosBindingValue::Expression(e) => Some(ljos_syntax::text(source, e.span()).to_owned()),
        LjosBindingValue::Statement(s) => Some(ljos_syntax::text(source, s.span()).to_owned()),
        LjosBindingValue::Object(o) => Some(ljos_syntax::text(source, o.span).to_owned()),
        LjosBindingValue::Objects(list) => {
            array_span(source, list).map(|span| ljos_syntax::text(source, span).to_owned())
        }
    };
    let blank = |kind, name: String, start: u32, end: u32| Member {
        kind,
        name,
        ty: None,
        value: None,
        params: None,
        readonly: false,
        required: false,
        default: false,
        start: start as usize,
        end: end as usize,
    };
    object
        .members
        .iter()
        .filter_map(|member| match member {
            LjosMember::Property(p) => Some(Member {
                ty: p
                    .type_name
                    .as_ref()
                    .map(|t| ljos_syntax::text(source, t.span).to_owned()),
                value: p.value.as_ref().and_then(value_text),
                readonly: p.is_readonly,
                required: p.is_required,
                default: p.is_default,
                ..blank(
                    MemberKind::Property,
                    p.name.name.to_string(),
                    p.span.start,
                    p.span.end,
                )
            }),
            LjosMember::Signal(s) => {
                let text = ljos_syntax::text(source, s.span);
                let params = text
                    .find('(')
                    .zip(text.rfind(')'))
                    .filter(|(open, close)| open < close)
                    .map(|(open, close)| text[open + 1..close].trim().to_owned());
                Some(Member {
                    params,
                    ..blank(
                        MemberKind::Signal,
                        s.name.name.to_string(),
                        s.span.start,
                        s.span.end,
                    )
                })
            }
            LjosMember::Function(f) => {
                let name = f.name()?.to_string();
                let params = ljos_syntax::text(source, f.params.span);
                let params = params
                    .strip_prefix('(')
                    .and_then(|p| p.strip_suffix(')'))
                    .unwrap_or(params)
                    .trim()
                    .to_owned();
                Some(Member {
                    params: Some(params),
                    value: f
                        .body
                        .as_ref()
                        .map(|b| ljos_syntax::text(source, b.span).to_owned()),
                    ..blank(MemberKind::Function, name, f.span.start, f.span.end)
                })
            }
            LjosMember::Binding(b) if is_handler(&b.name.to_string()) => Some(Member {
                value: value_text(&b.value),
                ..blank(
                    MemberKind::Handler,
                    b.name.to_string(),
                    b.span.start,
                    b.span.end,
                )
            }),
            _ => None,
        })
        .collect()
}

/// Where the id of the object starting at `start` is written.
pub fn id_member(source: &str, start: usize) -> Option<std::ops::Range<usize>> {
    let allocator = Allocator::default();
    let parsed = ljos_syntax::parse(&allocator, source);
    object_at(&parsed.document.root, start)?
        .members
        .iter()
        .find_map(|member| match member {
            LjosMember::Binding(b) if b.name.to_string() == "id" => {
                Some(b.span.start as usize..b.span.end as usize)
            }
            _ => None,
        })
}

fn object_at<'o, 'a>(object: &'o LjosObject<'a>, start: usize) -> Option<&'o LjosObject<'a>> {
    if object.span.start as usize == start {
        return Some(object);
    }
    let in_value = |value: &'o LjosBindingValue<'a>| match value {
        LjosBindingValue::Object(inner) => object_at(inner, start),
        LjosBindingValue::Objects(list) => list.iter().find_map(|o| object_at(o, start)),
        _ => None,
    };
    object.members.iter().find_map(|member| match member {
        LjosMember::Object(inner) => object_at(inner, start),
        LjosMember::Binding(b) => in_value(&b.value),
        LjosMember::Property(p) => p.value.as_ref().and_then(in_value),
        LjosMember::InlineComponent(c) => object_at(&c.object, start),
        _ => None,
    })
}

pub(crate) fn collect_bindings(
    source: &str,
    object: &LjosObject<'_>,
    prefix: &str,
    out: &mut Vec<Binding>,
) {
    for member in &object.members {
        match member {
            LjosMember::Binding(b) => {
                let name = format!("{prefix}{}", b.name);
                match &b.value {
                    LjosBindingValue::Expression(e) => {
                        let mut written = binding(source, name, e.span(), false);
                        written.literal = is_literal(e);
                        out.push(written);
                    }
                    LjosBindingValue::Statement(s) => {
                        out.push(binding(source, name, s.span(), false))
                    }
                    LjosBindingValue::Object(inner) if is_group(inner) => {
                        collect_bindings(source, inner, &format!("{name}."), out);
                    }
                    LjosBindingValue::Object(_) | LjosBindingValue::Objects(_) => {}
                }
            }
            LjosMember::Object(inner) if is_group(inner) => {
                collect_bindings(source, inner, &format!("{prefix}{}.", inner.type_name), out);
            }
            LjosMember::Property(p) => {
                let written = match &p.value {
                    None => None,
                    Some(LjosBindingValue::Expression(e)) => Some((e.span(), false)),
                    Some(LjosBindingValue::Statement(s)) => Some((s.span(), false)),
                    Some(LjosBindingValue::Object(o)) => Some((o.span, true)),
                    Some(LjosBindingValue::Objects(list)) => {
                        array_span(source, list).map(|span| (span, true))
                    }
                };
                if let Some((span, holds_objects)) = written {
                    let mut declared =
                        binding(source, format!("{prefix}{}", p.name.name), span, true);
                    declared.holds_objects = holds_objects;
                    let of_type = |name: &str| {
                        p.type_name
                            .as_ref()
                            .is_some_and(|t| t.name.to_string() == name)
                    };
                    declared.alias = of_type("alias");
                    declared.colour = of_type("color");
                    declared.literal = matches!(
                        &p.value,
                        Some(LjosBindingValue::Expression(e)) if is_literal(e)
                    );
                    out.push(declared);
                }
            }
            _ => {}
        }
    }
}

fn binding(source: &str, name: String, span: ljos_syntax::Span, declared: bool) -> Binding {
    Binding {
        name,
        value: ljos_syntax::text(source, span).to_owned(),
        start: span.start as usize,
        end: span.end as usize,
        declared,
        alias: false,
        holds_objects: false,
        colour: false,
        literal: false,
    }
}

/// Whether `text`, all of it, is what QML reads as a literal: the same answer
/// a binding written that way gets.
pub fn is_literal_text(text: &str) -> bool {
    const BEFORE: &str = "Item { a: ";
    let source = format!("{BEFORE}{text}\n}}");
    let allocator = ljos_syntax::Allocator::default();
    let parsed = ljos_syntax::parse(&allocator, &source);
    if !parsed.is_ok() {
        return false;
    }
    let [LjosMember::Binding(binding)] = parsed.document.root.members.as_slice() else {
        return false;
    };
    let LjosBindingValue::Expression(e) = &binding.value else {
        return false;
    };
    // `1\n b: 2` and `1 // why` parse too: the value has to be all there is.
    let span = e.span();
    is_literal(e)
        && span.start as usize == BEFORE.len()
        && span.end as usize == BEFORE.len() + text.len()
}

fn is_literal(e: &ljos_syntax::js::Expression<'_>) -> bool {
    use ljos_syntax::js;
    match e {
        js::Expression::BooleanLiteral(_)
        | js::Expression::NullLiteral(_)
        | js::Expression::NumericLiteral(_)
        | js::Expression::StringLiteral(_) => true,
        js::Expression::TemplateLiteral(t) => t.expressions.is_empty(),
        js::Expression::UnaryExpression(u) => {
            matches!(
                u.operator,
                js::UnaryOperator::UnaryNegation | js::UnaryOperator::UnaryPlus
            ) && matches!(u.argument, js::Expression::NumericLiteral(_))
        }
        _ => false,
    }
}

/// `[ ... ]` around a list of objects, whose own span ends at its objects.
fn array_span(source: &str, list: &[LjosObject<'_>]) -> Option<ljos_syntax::Span> {
    let first = list.first()?.span.start;
    let last = list.last()?.span.end;
    let open = source[..first as usize].rfind('[')? as u32;
    let close = last + source[last as usize..].find(']')? as u32 + 1;
    Some(ljos_syntax::Span::new(open, close))
}

pub(crate) fn literal_string(value: &str) -> Option<String> {
    let inner = value
        .strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .or_else(|| value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))?;
    (!inner.contains(['\\', '"', '\''])).then(|| inner.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_literal_in_any_of_qmls_forms_is_all_of_the_text() {
        for good in [
            "1",
            ".7",
            "0x20",
            "-1",
            "+1",
            "1e3",
            "true",
            "null",
            "'world'",
            "\"world\"",
            "`world`",
        ] {
            assert!(is_literal_text(good), "{good}");
        }
        for bad in [
            "",
            "cube",
            "1 + 1",
            "`${a}`",
            "Qt.red",
            "undefined",
            "1\n b: 2",
            "1 }\nItem {",
            "1 // why",
            "{ return 1 }",
            "Item {}",
            "[1]",
        ] {
            assert!(!is_literal_text(bad), "{bad}");
        }
    }

    #[test]
    fn groups_are_bindings_not_objects() {
        let nodes = outline(
            "Item {\n    id: root\n    font { bold: true }\n    Text { font.pixelSize: 3 }\n    Text { objectName: \"t\" }\n}\n",
        )
        .unwrap();
        let paths: Vec<String> = nodes.iter().map(|n| n.path.to_string()).collect();
        assert_eq!(paths, ["root", "root/0", "root/1"]);
        assert_eq!(nodes[0].bindings[1].name, "font.bold");
        assert_eq!(nodes[1].bindings[0].name, "font.pixelSize");
        assert_eq!(
            nodes[1].key,
            [
                KeySeg::Id("root".into()),
                KeySeg::Typed {
                    ty: "Text".into(),
                    nth: 0
                }
            ]
        );
        assert_eq!(nodes[2].key[1], KeySeg::Named("t".into()));
    }

    #[test]
    fn imports_are_modules_and_paths_as_written() {
        let found = imports(
            "import QtQuick 2.15\nimport App.Media as Media\nimport \"parts\"\nimport \"util.js\" as U\nItem {}\n",
        )
        .unwrap();
        assert_eq!(
            found,
            [
                Import::Module {
                    uri: "QtQuick".into(),
                    alias: None
                },
                Import::Module {
                    uri: "App.Media".into(),
                    alias: Some("Media".into())
                },
                Import::Path {
                    path: "parts".into(),
                    alias: None
                },
                Import::Path {
                    path: "util.js".into(),
                    alias: Some("U".into())
                },
            ]
        );
        assert_eq!(imports("Item {"), None);
    }
}
