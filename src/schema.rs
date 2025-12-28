use itertools::Itertools;
use ownable::traits::IntoOwned;
use protobuf_ast_parser::ast::{
    Enum, EnumEntry, EnumVariant, Field, FieldModifier, MapValue, Message, MessageEntry, OneOf,
    OneOfEntry, Root, RootEntry, Rpc, Service, ServiceEntry,
};
use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::error::Error;
use std::io::{BufWriter, Write};
use std::ops::Deref;
use std::path::Path;

#[derive(Debug, Clone)]
pub struct ProfileDirective {
    pub name: String,
}

#[derive(Debug, Clone)]
pub enum SkipDirective {
    Message { ident: String },
    Rpc { service: String, rpc: String },
}

#[derive(Debug, Clone)]
pub struct OverrideDirective {
    pub ident: String,
    pub target_ident: String,
}

#[derive(Debug, Clone)]
pub struct ImportDirective {
    pub ident: String,
    pub module_path: String,
}

#[derive(Debug, Clone)]
pub struct UnwrapDirective {
    pub ident: String,
}

#[derive(Debug, Clone)]
pub enum Directive {
    Profile(ProfileDirective),
    Skip(SkipDirective),
    Override(OverrideDirective),
    Import(ImportDirective),
    Unwrap(UnwrapDirective),
}

impl Directive {
    pub fn parse_from_line(line: &str) -> Result<Option<Directive>, String> {
        let Some(directive_start) = line.find('@') else {
            return Ok(None);
        };

        let line = line.split_at(directive_start + 1).1;
        let mut iter = line.split(' ');

        let Some(directive_name) = iter.next() else {
            return Err("Unable to get directive name".to_string());
        };

        match directive_name {
            "profile" => {
                let Some(profile_name) = iter.next() else {
                    return Err("Unable to get profile name".to_string());
                };

                Ok(Some(Directive::Profile(ProfileDirective {
                    name: profile_name.to_string(),
                })))
            }

            "skip" => Ok(Some(Directive::Skip(match iter.next() {
                None => {
                    return Err("Unable to get skip type".to_string());
                }

                Some("message") => SkipDirective::Message {
                    ident: iter
                        .next()
                        .ok_or("Unable to get message ident for skip")?
                        .to_string(),
                },
                Some("rpc") => SkipDirective::Rpc {
                    service: iter
                        .next()
                        .ok_or("Unable to get service ident for skip")?
                        .to_string(),
                    rpc: iter
                        .next()
                        .ok_or("Unable to get rpc ident for skip")?
                        .to_string(),
                },

                Some(val) => {
                    return Err(format!("Unknown skip type `{val}`"));
                }
            }))),

            "override" => Ok(Some(Directive::Override(OverrideDirective {
                ident: iter
                    .next()
                    .ok_or("Unable to get ident for override")?
                    .to_string(),
                target_ident: iter
                    .next()
                    .ok_or("Unable to get target ident for override")?
                    .to_string(),
            }))),

            "import" => Ok(Some(Directive::Import(ImportDirective {
                ident: iter
                    .next()
                    .ok_or("Unable to get ident for import")?
                    .to_string(),
                module_path: iter
                    .next()
                    .ok_or("Unable to get module path for import")?
                    .to_string(),
            }))),

            "unwrap" => {
                let Some(ident) = iter.next() else {
                    return Err("Unable to get ident for unwrap".to_string());
                };

                Ok(Some(Directive::Unwrap(UnwrapDirective {
                    ident: ident.to_string(),
                })))
            }

            _ => Ok(None),
        }
    }

    pub fn to_argument(&self) -> String {
        match self {
            Directive::Profile(inner) => format!("--profile '{}'", inner.name),
            Directive::Skip(inner) => match inner {
                SkipDirective::Message { ident } => {
                    format!("--skip-msg '{}'", ident)
                }
                SkipDirective::Rpc { service, rpc } => {
                    format!("--skip-rpc '{}:{}'", service, rpc)
                }
            },
            Directive::Override(inner) => {
                format!("--override '{}:{}'", inner.ident, inner.target_ident)
            }
            Directive::Import(inner) => format!("--import '{}:{}'", inner.ident, inner.module_path),
            Directive::Unwrap(inner) => format!("--unwrap '{}'", inner.ident),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Profile {
    pub name: Option<String>,
    pub directives: Box<[Directive]>,
}

impl Profile {
    pub fn from_ast(ast: &Root) -> Result<Vec<Profile>, String> {
        let directives = {
            let mut directives = Vec::<Directive>::new();
            let mut ast_iter = ast.iter();

            loop {
                let Some(RootEntry::Comment(comment)) = ast_iter.next() else {
                    break;
                };

                directives.append(
                    &mut comment
                        .text
                        .split('\n')
                        .map(Directive::parse_from_line)
                        .flatten_ok()
                        .collect::<Result<Vec<_>, String>>()?,
                );
            }

            directives
        };

        let mut profiles = Vec::<Profile>::new();
        let mut directive_iter = directives.into_iter().peekable();

        while let Some(Directive::Profile(profile_directive)) = directive_iter.next() {
            let directives = directive_iter
                .peeking_take_while(|directive| !matches!(directive, Directive::Profile(_)))
                .collect::<Box<[_]>>();

            profiles.push(Profile {
                name: Some(profile_directive.name),
                directives,
            })
        }

        Ok(profiles)
    }
}

#[derive(Debug)]
pub struct SerializeState {
    message_skips: Box<[String]>,
    rpc_skips: Box<[(String, String)]>,
    overrides: HashMap<String, String>,
    imports: HashMap<String, String>,
    unwraps: Box<[String]>,

    idents: Vec<String>,
}

impl SerializeState {
    pub fn new(
        ast: &Root,
        cli_profile: &Profile,
        selected_profile_name: Option<String>,
    ) -> Result<Self, String> {
        let mut profiles = Profile::from_ast(ast)?;
        profiles.push(cli_profile.clone());
        profiles.push(Profile {
            name: None,
            directives: vec![
                Directive::Override(OverrideDirective {
                    ident: "google.protobuf.Empty".to_string(),
                    target_ident: "z.void()".to_string(),
                }),
                Directive::Override(OverrideDirective {
                    ident: "google.protobuf.Timestamp".to_string(),
                    target_ident: "z.date()".to_string(),
                }),
                Directive::Override(OverrideDirective {
                    ident: "google.protobuf.Any".to_string(),
                    target_ident: "z.any()".to_string(),
                }),
            ]
            .into_boxed_slice(),
        });

        let mut message_skips = Vec::<String>::new();
        let mut rpc_skips = Vec::<(String, String)>::new();
        let mut overrides = HashMap::<String, String>::new();
        let mut imports = HashMap::<String, String>::new();
        let mut unwraps = Vec::<String>::new();

        for directive in profiles
            .into_iter()
            .filter(|profile| {
                profile.name.is_none()
                    || profile.name == selected_profile_name
                    || profile.name.as_ref().unwrap() == "all"
            })
            .flat_map(|profile| profile.directives.into_iter())
        {
            match directive {
                Directive::Skip(data) => match data {
                    SkipDirective::Message { ident } => message_skips.push(ident),
                    SkipDirective::Rpc { rpc, service } => rpc_skips.push((service, rpc)),
                },

                Directive::Override(data) => {
                    overrides.insert(data.ident, data.target_ident);
                }

                Directive::Import(data) => {
                    imports.insert(data.ident, data.module_path);
                }

                Directive::Unwrap(data) => {
                    unwraps.push(data.ident);
                }

                _ => {}
            }
        }

        Ok(SerializeState {
            message_skips: message_skips.into_boxed_slice(),
            rpc_skips: rpc_skips.into_boxed_slice(),
            overrides,
            imports,
            unwraps: unwraps.into_boxed_slice(),
            idents: vec![],
        })
    }

    fn _guess_type_schema(&self, r#type: &str) -> Option<String> {
        if self.idents.iter().any(|x| x.eq(r#type)) {
            return Some(format!("{}Schema", r#type));
        }

        if let Some(r#override) = self.overrides.get(r#type) {
            return Some(r#override.clone());
        }

        if self.imports.contains_key(r#type) {
            return Some(format!("{}Schema", r#type));
        }

        if let Some(inner) = r#type
            .strip_prefix("map<")
            .and_then(|value| value.strip_suffix('>'))
            && let Some((key, value)) = inner.split_once(',')
        {
            return Some(format!(
                "z.record({}, {})",
                match key.trim() {
                    "string" => "z.string()".to_string(),
                    _ => "z.string()".to_string(),
                },
                self.guess_type_schema(value.trim())?
            ));
        }

        match r#type {
            "int32" | "sint32" | "sfixed32" | "uint32" | "fixed32" => {
                Some("z.number().int()".to_string())
            }
            "int64" | "sint64" | "sfixed64" | "uint64" | "fixed64" => {
                Some("z.bigint()".to_string())
            }

            "double" | "float" => Some("z.number()".to_string()),
            "bool" => Some("z.boolean()".to_string()),
            "string" => Some("z.string()".to_string()),
            "bytes" => Some("z.string()".to_string()),
            "JS_STRING" => Some("z.string()".to_string()),
            _ => None,
        }
    }

    pub fn guess_type_schema(&self, r#type: &str) -> Option<String> {
        let short = r#type.rsplit_once('.').map(|(_, r)| r).unwrap_or(r#type);

        self._guess_type_schema(short)
            .or_else(|| self._guess_type_schema(r#type.trim_start_matches('.')))
    }
}

pub fn flat_message(mut message: Message) -> Vec<RootEntry> {
    let mut left = Vec::<RootEntry>::new();
    let mut right = Vec::<MessageEntry>::new();

    let mut flatten_idents = HashMap::<String, String>::new();

    for entry in message.entries.into_iter() {
        match entry {
            MessageEntry::Field(e) => right.push(MessageEntry::Field(e)),
            MessageEntry::OneOf(e) => right.push(MessageEntry::OneOf(e)),

            MessageEntry::Message(mut e) => {
                let new_ident = format!("{}_{}", message.ident, e.ident);
                flatten_idents.insert(e.ident.to_string(), new_ident.clone());

                e.ident = Cow::from(new_ident);

                left.append(&mut flat_message(e))
            }

            MessageEntry::Enum(mut e) => {
                let new_ident = format!("{}_{}", message.ident, e.ident);
                flatten_idents.insert(e.ident.to_string(), new_ident.clone());

                e.ident = Cow::from(new_ident);

                left.push(RootEntry::Enum(e))
            }
            _ => {}
        }
    }

    let fixup_fields = |fields: &mut dyn Iterator<Item = &mut Field>| {
        for field in fields {
            if let Some(flatten_ident) = flatten_idents.get(field.r#type.deref()) {
                field.r#type = Cow::from(flatten_ident.to_string());
            }
        }
    };

    // fixup current message fields.
    fixup_fields(&mut right.iter_mut().filter_map(|entry| match entry {
        MessageEntry::Field(field) => Some(field),
        _ => None,
    }));

    // fixup current message oneOfs
    fixup_fields(
        &mut right
            .iter_mut()
            .filter_map(|entry| match entry {
                MessageEntry::OneOf(one_of) => Some(one_of),
                _ => None,
            })
            .flat_map(|one_of| {
                one_of.entries.iter_mut().filter_map(|entry| match entry {
                    OneOfEntry::Field(field) => Some(field),
                    _ => None,
                })
            }),
    );

    // fixup extracted messages
    fixup_fields(
        &mut left
            .iter_mut()
            .filter_map(|entry| match entry {
                RootEntry::Message(message) => Some(message),
                _ => None,
            })
            .flat_map(|message| {
                message.entries.iter_mut().filter_map(|entry| match entry {
                    MessageEntry::Field(field) => Some(field),
                    _ => None,
                })
            }),
    );

    message.entries = right;
    left.push(RootEntry::Message(message));

    left
}

pub fn flat_ast(ast: &Root) -> Root<'static> {
    let mut flat_ast = Vec::<RootEntry>::new();

    for entry in ast.clone().into_owned() {
        match entry {
            RootEntry::Message(m) => flat_ast.append(&mut flat_message(m)),
            e => flat_ast.push(e),
        }
    }

    flat_ast
}

fn extract_entry_name<'a>(entry: &'a RootEntry) -> Option<&'a str> {
    match entry {
        RootEntry::Service(e) => Some(e.ident.deref()),
        RootEntry::Message(e) => Some(e.ident.deref()),
        RootEntry::Enum(e) => Some(e.ident.deref()),
        _ => None,
    }
}

fn cmp_entries(a: &RootEntry, b: &RootEntry) -> Ordering {
    let has_field = |a: &RootEntry, b: &RootEntry| -> bool {
        if let RootEntry::Message(message) = a {
            let b_name = extract_entry_name(b);

            let contains = |f: &Field| {
                let field_type = f
                    .r#type
                    .rsplit_once('.')
                    .map(|(_, r)| r)
                    .unwrap_or(f.r#type.deref());

                Some(field_type).eq(&b_name)
            };

            message.entries.iter().any(|e| match e {
                MessageEntry::Field(f) => contains(f),
                MessageEntry::OneOf(o) => o.entries.iter().any(|e| {
                    if let OneOfEntry::Field(f) = e {
                        return contains(f);
                    }

                    false
                }),
                _ => false,
            })
        } else {
            false
        }
    };

    if has_field(a, b) {
        Ordering::Greater
    } else if has_field(b, a) {
        Ordering::Less
    } else {
        let cmp =
            matches!(a, RootEntry::Service { .. }).cmp(&matches!(b, RootEntry::Service { .. }));

        if let Ordering::Equal = cmp {
            extract_entry_name(a).cmp(&extract_entry_name(b))
        } else {
            cmp
        }
    }
}

fn serialize_header(
    file_path: &Path,
    selected_profile_name: Option<&str>,
    cli_profile: &Profile,
    buf: &mut BufWriter<Vec<u8>>,
) -> std::io::Result<()> {
    buf.write_all("// Code generated by web-schema-gen. DO NOT EDIT.\n".as_bytes())?;
    buf.write_fmt(format_args!("// source: {}\n", file_path.to_string_lossy()))?;
    buf.write_all("// arguments:\n".as_bytes())?;

    if let Some(value) = selected_profile_name {
        buf.write_fmt(format_args!("//\t--profile {}\n", value))?;
    }

    for directive in cli_profile.directives.iter() {
        buf.write_fmt(format_args!("//\t{}\n", directive.to_argument()))?;
    }

    buf.write_all("//\n".as_bytes())?;
    buf.write_all("// noinspection JSUnusedGlobalSymbols\n".as_bytes())?;
    buf.write_all("/* eslint-disable */\n\n".as_bytes())?;

    Ok(())
}

fn serialize_imports(
    buf: &mut impl Write,
    imports: &HashMap<String, String>,
) -> std::io::Result<()> {
    buf.write_all("import { z } from \"zod/v4\";\n\n".as_bytes())?;

    let mut reverse_map = HashMap::<&str, Vec<&str>>::new();

    for (ident, module_path) in imports {
        if !reverse_map.contains_key(module_path.as_str()) {
            reverse_map.insert(module_path, Vec::new());
        }

        reverse_map
            .get_mut(module_path.as_str())
            .unwrap()
            .push(ident);
    }

    for (module_path, idents) in reverse_map {
        buf.write_fmt(format_args!(
            "import {{ {} }} from {};\n",
            idents
                .into_iter()
                .map(|ident| format!("{}Schema", ident))
                .join(", "),
            module_path
        ))?;
    }

    buf.write_all("\n".as_bytes())?;

    Ok(())
}

pub trait Serialize {
    fn serialize(&self, buf: &mut impl Write, state: &mut SerializeState) -> std::io::Result<()>;
}

impl Serialize for Service<'_> {
    fn serialize(&self, buf: &mut impl Write, state: &mut SerializeState) -> std::io::Result<()> {
        let rpcs = self
            .entries
            .iter()
            .filter_map(|entry| {
                if let ServiceEntry::Rpc(rpc) = entry {
                    Some(rpc)
                } else {
                    None
                }
            })
            .filter(|rpc| {
                !state
                    .rpc_skips
                    .iter()
                    .any(|x| x.0 == self.ident && x.1 == rpc.ident.deref())
            })
            .collect_vec();

        for Rpc {
            ident,
            request,
            reply,
            ..
        } in rpcs
        {
            let request_type = state
                .guess_type_schema(request)
                .unwrap_or(format!("/* Unknown type `{request}` */ {request}"));

            let reply_type = state
                .guess_type_schema(reply)
                .unwrap_or(format!("/* Unknown type `{reply}` */ {reply}"));

            if !state.idents.contains(&format!("{}Request", ident)) {
                buf.write_fmt(format_args!(
                    "export const {}RequestSchema = {};\n",
                    ident, request_type
                ))?;

                buf.write_fmt(format_args!(
                    "export type {}Request = z.infer<typeof {}RequestSchema>;\n\n",
                    ident, ident
                ))?;
            }

            if !state.idents.contains(&format!("{}Reply", ident)) {
                buf.write_fmt(format_args!(
                    "export const {}ReplySchema = {};\n",
                    ident, reply_type
                ))?;

                buf.write_fmt(format_args!(
                    "export type {}Reply = z.infer<typeof {}ReplySchema>;\n\n\n",
                    ident, ident
                ))?;
            }
        }

        Ok(())
    }
}

fn snake_case_to_camel_case(name: &str) -> String {
    name.split('_')
        .enumerate()
        .map(|(index, s)| {
            if index == 0 {
                return s.to_string();
            }

            let mut chars = s.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        })
        .join("")
}

impl Serialize for Message<'_> {
    fn serialize(&self, buf: &mut impl Write, state: &mut SerializeState) -> std::io::Result<()> {
        if state.message_skips.iter().any(|x| x.eq(self.ident.deref())) {
            return Ok(());
        }

        let one_ofs = self.entries.iter().filter_map(|entry| {
            if let MessageEntry::OneOf(e) = entry {
                Some(e)
            } else {
                None
            }
        });

        let mut fields = self
            .entries
            .iter()
            .filter_map(|entry| {
                if let MessageEntry::Field(e) = entry {
                    Some(e)
                } else {
                    None
                }
            })
            .peekable();

        let no_fields = fields.peek().is_none();

        for OneOf { ident, entries } in one_ofs {
            let ident = if no_fields {
                self.ident.to_string()
            } else {
                format!("{}_{}", self.ident, ident)
            };

            let fields = entries.iter().filter_map(|entry| {
                if let OneOfEntry::Field(e) = entry {
                    Some(e)
                } else {
                    None
                }
            });

            buf.write_fmt(format_args!(
                "export const {}Schema = z.union([{}]);\n",
                ident,
                fields
                    .map(|field| state
                        .guess_type_schema(&field.r#type)
                        .unwrap_or(format!("/* Unknown type {} */", field.r#type)))
                    .join(", ")
            ))?;

            buf.write_fmt(format_args!(
                "export type {} = z.infer<typeof {}Schema>;\n\n",
                ident, ident,
            ))?;

            state.idents.push(ident.to_string());
        }

        if no_fields {
            return Ok(());
        }

        let unwrap_message = if let (_, Some(count)) = fields.size_hint()
            && state.unwraps.iter().any(|x| x.eq(self.ident.deref()))
        {
            count == 1
        } else {
            false
        };

        if unwrap_message {
            buf.write_fmt(format_args!("export const {}Schema = ", self.ident))?;
        } else {
            buf.write_fmt(format_args!(
                "export const {}Schema = z.object({{\n",
                self.ident
            ))?;
        }

        for Field {
            ident,
            r#type,
            modifier,
            options,
            ..
        } in fields
        {
            let ident = snake_case_to_camel_case(ident);

            let replaced_type = options.iter().find_map(|entry| {
                if entry.key.eq("jstype")
                    && let MapValue::Ident(value) = &entry.value
                {
                    Some(value.to_string())
                } else {
                    None
                }
            });

            let field_type = if let Some(r) = replaced_type
                && let Some(t) = state.guess_type_schema(&r)
            {
                t
            } else {
                state
                    .guess_type_schema(r#type)
                    .unwrap_or(format!("/* Unknown type {} */", r#type))
            };

            let field_type = match modifier {
                None | Some(FieldModifier::Required) => field_type,
                Some(FieldModifier::Optional) => format!("{}.optional()", field_type),
                Some(FieldModifier::Repeated) => format!("z.array({})", field_type),
            };

            if unwrap_message {
                buf.write_all(field_type.as_bytes())?;
            } else {
                buf.write_fmt(format_args!("\t{}: {},\n", ident, field_type))?;
            }
        }

        buf.write_all(if unwrap_message { ";\n" } else { "});\n" }.as_bytes())?;

        buf.write_fmt(format_args!(
            "export type {} = z.infer<typeof {}Schema>;\n\n",
            self.ident, self.ident
        ))?;

        state.idents.push(self.ident.to_string());

        Ok(())
    }
}

impl Serialize for Enum<'_> {
    fn serialize(&self, buf: &mut impl Write, state: &mut SerializeState) -> std::io::Result<()> {
        buf.write_fmt(format_args!("export enum {} {{\n", self.ident))?;

        let variants = self.entries.iter().filter_map(|entry| {
            if let EnumEntry::Variant(EnumVariant { ident, value, .. }) = entry {
                Some((ident, value))
            } else {
                None
            }
        });

        for (ident, value) in variants {
            buf.write_fmt(format_args!("\t{} = {},\n", ident, value))?;
        }

        buf.write_all("}\n".as_bytes())?;

        buf.write_fmt(format_args!(
            "export const {}Schema = z.enum({});\n\n",
            self.ident, self.ident
        ))?;

        state.idents.push(self.ident.to_string());

        Ok(())
    }
}

impl Serialize for RootEntry<'_> {
    fn serialize(&self, buf: &mut impl Write, state: &mut SerializeState) -> std::io::Result<()> {
        match self {
            RootEntry::Service(e) => e.serialize(buf, state)?,
            RootEntry::Message(e) => e.serialize(buf, state)?,
            RootEntry::Enum(e) => e.serialize(buf, state)?,
            _ => {}
        }

        Ok(())
    }
}

pub fn serialize(
    file_path: &Path,
    ast: &Root,
    cli_profile: &Profile,
    selected_profile_name: Option<String>,
) -> Result<String, Box<dyn Error>> {
    let mut state = SerializeState::new(ast, cli_profile, selected_profile_name.clone())?;

    let ast = flat_ast(ast)
        .into_iter()
        .sorted_by(cmp_entries)
        .collect_vec();

    let mut buf = BufWriter::new(Vec::new());

    serialize_header(
        file_path,
        selected_profile_name.as_deref(),
        cli_profile,
        &mut buf,
    )?;
    serialize_imports(&mut buf, &state.imports)?;

    for entry in ast {
        entry
            .serialize(&mut buf, &mut state)
            .expect("Failed to serialize entry");
    }

    let _ = buf.flush();

    String::from_utf8(buf.into_inner()?)
        .map_err(From::from)
        .map(|x| x.replace("\n\n\n", "\n\n"))
}
