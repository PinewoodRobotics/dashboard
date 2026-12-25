//! JSON text with a stable key order, two space indent, and short things kept on one line.

use alloc::borrow::ToOwned;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt::{self, Display, Write};
use serde::ser::{self, Serialize};

const LINE: usize = 110;

pub fn pretty<T: Serialize + ?Sized>(value: &T) -> String {
    let mut out = String::new();
    if let Ok(node) = value.serialize(Tree) {
        node.pretty(0, 0, &mut out);
    }
    out.push('\n');
    out
}

pub fn compact<T: Serialize + ?Sized>(value: &T) -> String {
    value.serialize(Tree).map(|node| node.line()).unwrap_or_default()
}

enum Node {
    /// Already JSON text.
    Plain(String),
    List(Vec<Node>),
    Object(Vec<(String, Node)>),
}

fn quoted(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_default()
}

impl Node {
    fn line(&self) -> String {
        let mut out = String::new();
        self.write_line(&mut out);
        out
    }

    fn write_line(&self, out: &mut String) {
        match self {
            Node::Plain(text) => out.push_str(text),
            Node::List(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    item.write_line(out);
                }
                out.push(']');
            }
            Node::Object(fields) => {
                if fields.is_empty() {
                    out.push_str("{}");
                    return;
                }
                out.push_str("{ ");
                for (i, (key, value)) in fields.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    let _ = write!(out, "{}: ", quoted(key));
                    value.write_line(out);
                }
                out.push_str(" }");
            }
        }
    }

    /// `used`: characters already on this line.
    fn pretty(&self, indent: usize, used: usize, out: &mut String) {
        let flat = matches!(self, Node::List(items) if items.iter().all(|i| matches!(i, Node::Plain(_))));
        let line = self.line();
        if flat || matches!(self, Node::Plain(_)) || used + line.len() <= LINE && indent > 0 {
            out.push_str(&line);
            return;
        }
        let newline = |out: &mut String, indent: usize| {
            out.push('\n');
            out.extend(core::iter::repeat_n(' ', indent));
        };
        let inner = indent + 2;
        let (open, close, count) = match self {
            Node::Object(fields) => ('{', '}', fields.len()),
            Node::List(items) => ('[', ']', items.len()),
            Node::Plain(_) => return,
        };
        out.push(open);
        for i in 0..count {
            newline(out, inner);
            match self {
                Node::Object(fields) => {
                    let key = quoted(&fields[i].0);
                    let _ = write!(out, "{key}: ");
                    fields[i].1.pretty(inner, inner + key.len() + 3, out);
                }
                Node::List(items) => items[i].pretty(inner, inner + 1, out),
                Node::Plain(_) => {}
            }
            if i + 1 < count {
                out.push(',');
            }
        }
        newline(out, indent);
        out.push(close);
    }
}

#[derive(Debug)]
struct Unsupported;

impl Display for Unsupported {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("not a JSON value")
    }
}
impl core::error::Error for Unsupported {}
impl ser::Error for Unsupported {
    fn custom<T: Display>(_: T) -> Self {
        Unsupported
    }
}

type Made = Result<Node, Unsupported>;

struct Tree;
struct Items(Vec<Node>);
/// Fields, the key waiting for its value, and the variant name of an enum.
struct Fields(Vec<(String, Node)>, String, Option<&'static str>);

fn plain(value: impl Display) -> Made {
    Ok(Node::Plain(value.to_string()))
}

macro_rules! plain_numbers {
    ($($name:ident: $type:ty),*) => { $( fn $name(self, v: $type) -> Made { plain(v) } )* };
}

impl ser::Serializer for Tree {
    type Ok = Node;
    type Error = Unsupported;
    type SerializeSeq = Items;
    type SerializeTuple = Items;
    type SerializeTupleStruct = Items;
    type SerializeTupleVariant = ser::Impossible<Node, Unsupported>;
    type SerializeMap = Fields;
    type SerializeStruct = Fields;
    type SerializeStructVariant = Fields;

    plain_numbers!(serialize_bool: bool, serialize_i8: i8, serialize_i16: i16, serialize_i32: i32, serialize_i64: i64,
        serialize_u8: u8, serialize_u16: u16, serialize_u32: u32, serialize_u64: u64);

    fn serialize_f32(self, v: f32) -> Made {
        self.serialize_f64(v as f64)
    }
    fn serialize_f64(self, v: f64) -> Made {
        if !v.is_finite() { plain("null") } else { plain(if v == 0.0 { 0.0 } else { v }) }
    }
    fn serialize_char(self, v: char) -> Made {
        plain(quoted(&v.to_string()))
    }
    fn serialize_str(self, v: &str) -> Made {
        plain(quoted(v))
    }
    fn serialize_bytes(self, _: &[u8]) -> Made {
        Err(Unsupported)
    }
    fn serialize_none(self) -> Made {
        plain("null")
    }
    fn serialize_some<T: Serialize + ?Sized>(self, v: &T) -> Made {
        v.serialize(self)
    }
    fn serialize_unit(self) -> Made {
        plain("null")
    }
    fn serialize_unit_struct(self, _: &'static str) -> Made {
        plain("null")
    }
    fn serialize_unit_variant(self, _: &'static str, _: u32, variant: &'static str) -> Made {
        plain(quoted(variant))
    }
    fn serialize_newtype_struct<T: Serialize + ?Sized>(self, _: &'static str, v: &T) -> Made {
        v.serialize(self)
    }
    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        v: &T,
    ) -> Made {
        Ok(Node::Object(alloc::vec![(variant.to_owned(), v.serialize(self)?)]))
    }
    fn serialize_seq(self, _: Option<usize>) -> Result<Items, Unsupported> {
        Ok(Items(Vec::new()))
    }
    fn serialize_tuple(self, _: usize) -> Result<Items, Unsupported> {
        Ok(Items(Vec::new()))
    }
    fn serialize_tuple_struct(self, _: &'static str, _: usize) -> Result<Items, Unsupported> {
        Ok(Items(Vec::new()))
    }
    fn serialize_tuple_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeTupleVariant, Unsupported> {
        Err(Unsupported)
    }
    fn serialize_map(self, _: Option<usize>) -> Result<Fields, Unsupported> {
        Ok(Fields(Vec::new(), String::new(), None))
    }
    fn serialize_struct(self, _: &'static str, _: usize) -> Result<Fields, Unsupported> {
        Ok(Fields(Vec::new(), String::new(), None))
    }
    fn serialize_struct_variant(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        _: usize,
    ) -> Result<Fields, Unsupported> {
        Ok(Fields(Vec::new(), String::new(), Some(variant)))
    }
}

macro_rules! items {
    ($trait:ident, $push:ident) => {
        impl ser::$trait for Items {
            type Ok = Node;
            type Error = Unsupported;
            fn $push<T: Serialize + ?Sized>(&mut self, v: &T) -> Result<(), Unsupported> {
                self.0.push(v.serialize(Tree)?);
                Ok(())
            }
            fn end(self) -> Made {
                Ok(Node::List(self.0))
            }
        }
    };
}
items!(SerializeSeq, serialize_element);
items!(SerializeTuple, serialize_element);
items!(SerializeTupleStruct, serialize_field);

macro_rules! fields {
    ($trait:ident) => {
        impl ser::$trait for Fields {
            type Ok = Node;
            type Error = Unsupported;
            fn serialize_field<T: Serialize + ?Sized>(&mut self, key: &'static str, v: &T) -> Result<(), Unsupported> {
                self.0.push((key.to_owned(), v.serialize(Tree)?));
                Ok(())
            }
            fn end(self) -> Made {
                let object = Node::Object(self.0);
                Ok(match self.2 {
                    Some(variant) => Node::Object(alloc::vec![(variant.to_owned(), object)]),
                    None => object,
                })
            }
        }
    };
}
fields!(SerializeStruct);
fields!(SerializeStructVariant);

impl ser::SerializeMap for Fields {
    type Ok = Node;
    type Error = Unsupported;
    fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<(), Unsupported> {
        let Node::Plain(text) = key.serialize(Tree)? else { return Err(Unsupported) };
        self.1 = serde_json::from_str(&text).map_err(|_| Unsupported)?;
        Ok(())
    }
    fn serialize_value<T: Serialize + ?Sized>(&mut self, v: &T) -> Result<(), Unsupported> {
        self.0.push((core::mem::take(&mut self.1), v.serialize(Tree)?));
        Ok(())
    }
    fn end(self) -> Made {
        Ok(Node::Object(self.0))
    }
}
