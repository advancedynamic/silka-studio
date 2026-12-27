//! Lays out Rust code exactly as `rustfmt` does.
//!
//! The generator writes code without caring about lines. `rustfmt` itself is
//! not used, because the computer of a Studio user may not have it. This knows
//! only the parts of Rust the generator writes; the tests compare its results
//! with the real `rustfmt`.
//!
//! The rules follow the structure of `rustfmt`: a piece of code is first tried
//! on one line, then with only its last part spread over lines, and then with
//! every part on a line of its own.

use std::cell::Cell;

use proc_macro2::{Delimiter, Spacing, TokenStream, TokenTree};
use quote::ToTokens;
use syn::punctuated::Punctuated;
use syn::{BinOp, Block, Expr, Item, Pat, RangeLimits, Stmt, Token, UnOp};

const MAX: usize = 100;
const TAB: usize = 4;
const CALL: usize = 60;
const ARRAY: usize = 60;
const CHAIN: usize = 60;
const STRUCT: usize = 18;
const IF_ELSE: usize = 50;
const LET_ELSE: usize = 50;

/// A line of this alone in the source is an empty line in the result.
pub const BLANK: &str = "//~";

/// Lays out a file. Comments are kept where a statement or an item can be.
pub fn rust(source: &str) -> String {
    let (head, code) = head(source);
    let file = match syn::parse_file(&marked(code)) {
        Ok(file) => file,
        Err(error) => {
            // The tests export every kind and action, so this is a mistake in
            // the generator. The code is still useful to a developer.
            debug_assert!(false, "{error}: {:?}\n{code}", error.span().start());
            return source.replace(BLANK, "");
        }
    };
    let mut out = head.to_string();
    out.push_str(&items(&file.items, 0));
    out.push('\n');
    out
}

/// The comment at the start of a file, with the empty line after it.
fn head(source: &str) -> (&str, &str) {
    let mut end = 0;
    for line in source.split_inclusive('\n') {
        let text = line.trim();
        if !(text.starts_with("//!") || text.is_empty() || text.starts_with("// ")) {
            break;
        }
        end += line.len();
    }
    source.split_at(end)
}

/// Turns comments into macros, so that they survive the parser.
fn marked(source: &str) -> String {
    let mut out = String::new();
    for line in source.lines() {
        let text = line.trim();
        if text == BLANK {
            out.push_str("blank__! {}");
        } else if text.starts_with("//") && !text.starts_with("///") {
            let text = text.trim_start_matches('/').trim();
            out.push_str(&format!("comment__! {{ {text:?} }}"));
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }
    out
}

#[derive(Debug, Clone, Copy)]
struct Shape {
    /// Characters left on this line.
    width: usize,
    /// Where the lines of this block begin.
    indent: usize,
    /// Characters already used after `indent`.
    offset: usize,
}

impl Shape {
    fn new(indent: usize) -> Self {
        Self {
            width: MAX.saturating_sub(indent),
            indent,
            offset: 0,
        }
    }
    /// A block inside this one, with the whole line for itself.
    fn block(self, more: usize) -> Self {
        Self::new(self.indent + more)
    }
    /// After `used` characters on the same line.
    fn after(self, used: usize) -> Option<Self> {
        Some(Self {
            width: self.width.checked_sub(used)?,
            offset: self.offset + used,
            ..self
        })
    }
    /// With `used` characters kept free at the end of the line.
    fn before(self, used: usize) -> Option<Self> {
        Some(Self {
            width: self.width.checked_sub(used)?,
            ..self
        })
    }
}

fn spaces(count: usize) -> String {
    " ".repeat(count)
}
fn new_line(indent: usize) -> String {
    format!("\n{}", spaces(indent))
}
fn width(text: &str) -> usize {
    text.chars().count()
}
fn first_line(text: &str) -> &str {
    text.split('\n').next().unwrap_or_default()
}
fn last_line(text: &str) -> &str {
    text.rsplit('\n').next().unwrap_or_default()
}
fn multi(text: &str) -> bool {
    text.contains('\n')
}
fn lines(text: &str) -> usize {
    text.lines().count()
}
fn new_lines(text: &str) -> usize {
    text.matches('\n').count()
}
/// Whether every line of a piece of code fits.
fn fits(text: &str, shape: Shape) -> bool {
    width(first_line(text)) <= shape.width && text.lines().skip(1).all(|line| width(line) <= MAX)
}

// Items

fn items(list: &[Item], indent: usize) -> String {
    let mut out = String::new();
    let mut before: Option<&Item> = None;
    let mut index = 0;
    while index < list.len() {
        let item = &list[index];
        index += 1;
        if marker(item) == Some(None) {
            continue;
        }
        // Consecutive imports are sorted as one group.
        if let Item::Use(_) = item {
            let start = index - 1;
            while matches!(list.get(index), Some(Item::Use(_))) {
                index += 1;
            }
            let mut uses: Vec<(Vec<String>, String)> = list[start..index]
                .iter()
                .filter_map(|item| match item {
                    Item::Use(item) => Some(import(item, indent)),
                    _ => None,
                })
                .collect();
            uses.sort_by(|a, b| {
                a.0.iter()
                    .map(|part| sort_key(part))
                    .cmp(b.0.iter().map(|part| sort_key(part)))
            });
            separate(
                &mut out,
                before,
                item,
                indent,
                &list[start.saturating_sub(1)],
            );
            let uses: Vec<String> = uses.into_iter().map(|(_, text)| text).collect();
            out.push_str(&uses.join(&new_line(indent)));
            before = Some(&list[index - 1]);
            continue;
        }
        separate(
            &mut out,
            before,
            item,
            indent,
            &list[(index - 1).saturating_sub(1)],
        );
        out.push_str(&match marker(item) {
            Some(Some(comment)) => comment,
            _ => one_item(item, indent),
        });
        before = Some(item);
    }
    out
}

/// Between two items goes an empty line, unless both are short and alike.
fn separate(out: &mut String, before: Option<&Item>, item: &Item, indent: usize, near: &Item) {
    let Some(before) = before else {
        return;
    };
    let alike = matches!(
        (before, item),
        (Item::Use(_), Item::Use(_))
            | (Item::Mod(_), Item::Mod(_))
            | (Item::Const(_), Item::Const(_))
    );
    let wants_blank = marker(near) == Some(None);
    if !alike && marker(before).is_none() || wants_blank {
        out.push('\n');
    }
    out.push_str(&new_line(indent));
}

/// `Some(None)` for an empty line, `Some(Some(…))` for a comment.
fn marker(item: &Item) -> Option<Option<String>> {
    match item {
        Item::Macro(item) => mac_marker(&item.mac),
        _ => None,
    }
}

fn mac_marker(mac: &syn::Macro) -> Option<Option<String>> {
    if mac.path.is_ident("blank__") {
        return Some(None);
    }
    if mac.path.is_ident("comment__") {
        let text = syn::parse2::<syn::LitStr>(mac.tokens.clone()).ok()?;
        return Some(Some(format!("// {}", text.value()).trim_end().to_string()));
    }
    None
}

/// `self`, `super` and `crate` first, then small letters, then types, then
/// constants.
fn sort_key(name: &str) -> (u8, String) {
    let class = match name {
        "self" => 0,
        "super" => 1,
        "crate" => 2,
        "*" => 6,
        "{" => 7,
        _ if name.starts_with(|c: char| c.is_ascii_lowercase()) => 3,
        _ if name.chars().any(|c| c.is_ascii_lowercase()) => 4,
        _ => 5,
    };
    (class, name.to_string())
}

fn import(item: &syn::ItemUse, indent: usize) -> (Vec<String>, String) {
    fn tree(tree: &syn::UseTree, path: &mut Vec<String>) -> String {
        match tree {
            syn::UseTree::Path(part) => {
                path.push(part.ident.to_string());
                let rest = self::import_tree(&part.tree, path);
                format!("{}::{rest}", part.ident)
            }
            other => self::import_tree(other, path),
        }
    }
    let mut path = Vec::new();
    let text = tree(&item.tree, &mut path);
    let before = format!("{}use ", visibility(&item.vis));
    let line = format!("{before}{text};");
    if width(&line) + indent <= MAX {
        return (path, line);
    }
    // Too long: the names in the braces fill lines.
    let Some((start, names)) = text.split_once('{') else {
        return (path, line);
    };
    let mut out = format!("{before}{start}{{");
    let mut used = MAX;
    for name in split_names(names.trim_end_matches('}')) {
        if used + 1 + width(&name) + 1 >= MAX {
            out.push_str(&new_line(indent + TAB));
            used = indent + TAB;
        } else {
            out.push(' ');
            used += 1;
        }
        out.push_str(&name);
        out.push(',');
        used += width(&name) + 1;
    }
    out.push_str(&new_line(indent));
    out.push_str("};");
    (path, out)
}

fn split_names(names: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut depth = 0;
    for c in names.chars() {
        match c {
            '{' => depth += 1,
            '}' => depth -= 1,
            ',' if depth == 0 => {
                out.push(String::new());
                continue;
            }
            _ => {}
        }
        if let Some(name) = out.last_mut() {
            name.push(c);
        }
    }
    out.iter()
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
        .collect()
}

fn import_tree(tree: &syn::UseTree, path: &mut Vec<String>) -> String {
    match tree {
        syn::UseTree::Path(part) => {
            path.push(part.ident.to_string());
            format!("{}::{}", part.ident, import_tree(&part.tree, path))
        }
        syn::UseTree::Name(name) => {
            path.push(name.ident.to_string());
            name.ident.to_string()
        }
        syn::UseTree::Rename(name) => {
            path.push(name.ident.to_string());
            format!("{} as {}", name.ident, name.rename)
        }
        syn::UseTree::Glob(_) => {
            path.push("*".into());
            "*".into()
        }
        syn::UseTree::Group(group) => {
            let mut names: Vec<(Vec<String>, String)> = group
                .items
                .iter()
                .map(|item| {
                    let mut path = Vec::new();
                    let text = import_tree(item, &mut path);
                    (path, text)
                })
                .collect();
            names.sort_by(|a, b| {
                a.0.iter()
                    .map(|part| sort_key(part))
                    .cmp(b.0.iter().map(|part| sort_key(part)))
            });
            if let [(own, only)] = names.as_slice() {
                path.extend(own.iter().cloned());
                return only.clone();
            }
            path.push("{".into());
            let names: Vec<String> = names.into_iter().map(|(_, text)| text).collect();
            format!("{{{}}}", names.join(", "))
        }
    }
}

fn visibility(vis: &syn::Visibility) -> String {
    match vis {
        syn::Visibility::Public(_) => "pub ".into(),
        syn::Visibility::Restricted(_) => format!("{} ", tokens(vis)),
        syn::Visibility::Inherited => String::new(),
    }
}

/// Doc comments and attributes, each on a line of its own.
fn attributes(attributes: &[syn::Attribute], indent: usize) -> String {
    let mut out = String::new();
    for attribute in attributes {
        if let syn::Meta::NameValue(pair) = &attribute.meta {
            if let (
                true,
                Expr::Lit(syn::ExprLit {
                    lit: syn::Lit::Str(text),
                    ..
                }),
            ) = (pair.path.is_ident("doc"), &pair.value)
            {
                out.push_str(format!("///{}", text.value()).trim_end());
                out.push_str(&new_line(indent));
                continue;
            }
        }
        out.push_str(&tokens(attribute));
        out.push_str(&new_line(indent));
    }
    out
}

fn one_item(item: &Item, indent: usize) -> String {
    match item {
        Item::Mod(item) => {
            let start = format!(
                "{}{}mod {}",
                attributes(&item.attrs, indent),
                visibility(&item.vis),
                item.ident
            );
            match &item.content {
                None => format!("{start};"),
                Some((_, list)) => format!(
                    "{start} {{{}{}{}}}",
                    new_line(indent + TAB),
                    items(list, indent + TAB),
                    new_line(indent)
                ),
            }
        }
        Item::Const(item) => constant(
            &item.attrs,
            &format!(
                "{}const {}: {}",
                visibility(&item.vis),
                item.ident,
                tokens(&item.ty)
            ),
            &item.expr,
            indent,
        ),
        Item::Type(item) => format!(
            "{}{}type {} = {};",
            attributes(&item.attrs, indent),
            visibility(&item.vis),
            item.ident,
            tokens(&item.ty)
        ),
        Item::Struct(item) => {
            let start = format!(
                "{}{}struct {}{}",
                attributes(&item.attrs, indent),
                visibility(&item.vis),
                item.ident,
                generics(&item.generics)
            );
            match &item.fields {
                syn::Fields::Unit => format!("{start};"),
                syn::Fields::Named(named) if named.named.is_empty() => format!("{start} {{}}"),
                syn::Fields::Named(named) => {
                    let inner = indent + TAB;
                    let mut out = format!("{start} {{");
                    for field in &named.named {
                        out.push_str(&new_line(inner));
                        out.push_str(&attributes(&field.attrs, inner));
                        out.push_str(&visibility(&field.vis));
                        if let Some(name) = &field.ident {
                            out.push_str(&format!("{name}: {},", tokens(&field.ty)));
                        }
                    }
                    out.push_str(&new_line(indent));
                    out.push('}');
                    out
                }
                syn::Fields::Unnamed(fields) => {
                    let fields: Vec<String> = fields
                        .unnamed
                        .iter()
                        .map(|field| format!("{}{}", visibility(&field.vis), tokens(&field.ty)))
                        .collect();
                    format!("{start}({});", fields.join(", "))
                }
            }
        }
        Item::Enum(item) => {
            let inner = indent + TAB;
            let mut out = format!(
                "{}{}enum {} {{",
                attributes(&item.attrs, indent),
                visibility(&item.vis),
                item.ident
            );
            for variant in &item.variants {
                out.push_str(&new_line(inner));
                out.push_str(&attributes(&variant.attrs, inner));
                out.push_str(&variant.ident.to_string());
                if let syn::Fields::Unnamed(fields) = &variant.fields {
                    let fields: Vec<String> = fields
                        .unnamed
                        .iter()
                        .map(|field| tokens(&field.ty))
                        .collect();
                    out.push_str(&format!("({})", fields.join(", ")));
                }
                out.push(',');
            }
            out.push_str(&new_line(indent));
            out.push('}');
            out
        }
        Item::Fn(item) => function(
            &item.attrs,
            &visibility(&item.vis),
            &item.sig,
            &item.block,
            indent,
        ),
        Item::Impl(item) => {
            let inner = indent + TAB;
            let mut out = attributes(&item.attrs, indent);
            out.push_str(&format!("impl{} ", generics(&item.generics)));
            if let Some((_, path, _)) = &item.trait_ {
                out.push_str(&format!("{} for ", tokens(path)));
            }
            out.push_str(&format!("{} {{", tokens(&item.self_ty)));
            if item.items.is_empty() {
                out.push('}');
                return out;
            }
            let mut first = true;
            for member in &item.items {
                if matches!(member, syn::ImplItem::Macro(item) if mac_marker(&item.mac).is_some()) {
                    continue;
                }
                if !first {
                    out.push('\n');
                }
                first = false;
                out.push_str(&new_line(inner));
                out.push_str(&match member {
                    syn::ImplItem::Fn(item) => function(
                        &item.attrs,
                        &visibility(&item.vis),
                        &item.sig,
                        &item.block,
                        inner,
                    ),
                    syn::ImplItem::Const(item) => constant(
                        &item.attrs,
                        &format!(
                            "{}const {}: {}",
                            visibility(&item.vis),
                            item.ident,
                            tokens(&item.ty)
                        ),
                        &item.expr,
                        inner,
                    ),
                    other => tokens(other),
                });
            }
            out.push_str(&new_line(indent));
            out.push('}');
            out
        }
        other => tokens(other),
    }
}

fn constant(attrs: &[syn::Attribute], start: &str, value: &Expr, indent: usize) -> String {
    let before = attributes(attrs, indent);
    format!(
        "{before}{}",
        assign(&format!("{start} ="), value, Shape::new(indent))
    )
}

fn generics(generics: &syn::Generics) -> String {
    if generics.params.is_empty() {
        String::new()
    } else {
        tokens(generics)
    }
}

fn function(
    attrs: &[syn::Attribute],
    vis: &str,
    sig: &syn::Signature,
    block: &Block,
    indent: usize,
) -> String {
    let start = format!(
        "{vis}{}fn {}{}(",
        if sig.asyncness.is_some() {
            "async "
        } else {
            ""
        },
        sig.ident,
        generics(&sig.generics)
    );
    let inputs: Vec<String> = sig.inputs.iter().map(tokens).collect();
    let output = match &sig.output {
        syn::ReturnType::Default => String::new(),
        syn::ReturnType::Type(_, ty) => format!(" -> {}", tokens(ty)),
    };
    let line = format!("{start}{}){output} {{", inputs.join(", "));
    let head = if width(&line) + indent <= MAX {
        line
    } else {
        let inner = new_line(indent + TAB);
        let inputs: String = inputs
            .iter()
            .map(|input| format!("{inner}{input},"))
            .collect();
        format!("{start}{inputs}{}){output} {{", new_line(indent))
    };
    let before = attributes(attrs, indent);
    if block.stmts.is_empty() {
        return format!("{before}{head}}}");
    }
    format!("{before}{head}{}", block_end(block, indent))
}

// Statements

/// What comes after the `{` of a block that is not empty.
fn block_end(block: &Block, indent: usize) -> String {
    let inner = indent + TAB;
    let mut out = String::new();
    let mut first = true;
    let count = block.stmts.len();
    for (index, statement) in block.stmts.iter().enumerate() {
        if let Stmt::Macro(item) = statement {
            match mac_marker(&item.mac) {
                Some(None) => {
                    // Not at the edges of a block.
                    if !first && index + 1 < count {
                        out.push('\n');
                    }
                    continue;
                }
                Some(Some(comment)) => {
                    out.push_str(&new_line(inner));
                    out.push_str(&comment);
                    first = false;
                    continue;
                }
                None => {}
            }
        }
        out.push_str(&new_line(inner));
        out.push_str(&one_statement(statement, Shape::new(inner)));
        first = false;
    }
    out.push_str(&new_line(indent));
    out.push('}');
    out
}

fn one_statement(statement: &Stmt, shape: Shape) -> String {
    match statement {
        Stmt::Local(local) => {
            let start = format!("let {}", tokens(&local.pat));
            let Some(init) = &local.init else {
                return format!("{start};");
            };
            let Some((_, other)) = &init.diverge else {
                return assign(&format!("{start} ="), &init.expr, shape);
            };
            let value = assign(&format!("{start} ="), &init.expr, shape);
            let value = value.trim_end_matches(';');
            let Expr::Block(other) = &**other else {
                return format!("{value} else {{}};");
            };
            if let [Stmt::Expr(only, end)] = other.block.stmts.as_slice() {
                let line = shape
                    .before(value.len())
                    .and_then(|shape| expr(only, shape));
                if let (Some(line), None) = (line, end) {
                    let line = format!("{value} else {{ {line} }};");
                    if !multi(&line) && width(&line) <= LET_ELSE {
                        return line;
                    }
                }
            }
            let gap = if multi(value) && last_line(value).trim_start().starts_with(')') {
                " ".to_string()
            } else if multi(value) || shape.indent + width(value) + 7 > MAX {
                new_line(shape.indent)
            } else {
                " ".to_string()
            };
            format!(
                "{value}{gap}else {{{};",
                block_end(&other.block, shape.indent)
            )
        }
        Stmt::Expr(value, end) => {
            let end = if end.is_some() { ";" } else { "" };
            let shape = shape.before(end.len()).unwrap_or(shape);
            let text = match value {
                Expr::If(value) => if_else(value, shape, true),
                other => expr(other, shape),
            };
            format!("{}{end}", text.unwrap_or_else(|| tokens(value)))
        }
        Stmt::Item(item) => one_item(item, shape.indent),
        Stmt::Macro(item) => {
            let end = if item.semi_token.is_some() { ";" } else { "" };
            let text = macro_call(&item.mac, shape.before(end.len()).unwrap_or(shape));
            format!("{}{end}", text.unwrap_or_else(|| tokens(&item.mac)))
        }
    }
}

/// `start value;`, where the value may go to the next line.
fn assign(start: &str, value: &Expr, shape: Shape) -> String {
    let here = shape.after(width(start) + 1).and_then(|s| s.before(1));
    match here.and_then(|here| right_side(value, here)) {
        Some(value) => format!("{start}{value};"),
        None => format!("{start} {};", tokens(value)),
    }
}

/// The right side of a `=`, with the space or the new line before it.
fn right_side(value: &Expr, here: Shape) -> Option<String> {
    let same = expr(value, here);
    if let Some(same) = &same {
        if !multi(same) && width(same) <= here.width {
            return Some(format!(" {same}"));
        }
    }
    let next_shape = Shape::new(here.indent + TAB).before(1)?;
    let next = expr(value, next_shape).filter(|next| fits(next, next_shape));
    let next = next.map(|next| (new_line(here.indent + TAB), next));
    match (same, next) {
        (Some(same), Some((line, next))) if next_is_better(&same, &next) => {
            Some(format!("{line}{next}"))
        }
        (Some(same), _) => Some(format!(" {same}")),
        (None, Some((line, next))) => Some(format!("{line}{next}")),
        (None, None) => None,
    }
}

fn next_is_better(same: &str, next: &str) -> bool {
    let opens = |text: &str, c: char| multi(text) && first_line(text).ends_with(c);
    !multi(next)
        || new_lines(same) > new_lines(next) + 1
        || ['(', '{', '[']
            .into_iter()
            .any(|c| opens(same, c) && !opens(next, c))
}

// Expressions

fn expr(value: &Expr, shape: Shape) -> Option<String> {
    let text = match value {
        Expr::MethodCall(_) | Expr::Field(_) | Expr::Await(_) | Expr::Try(_) => {
            return chain(value, shape)
        }
        Expr::Call(call) => {
            let callee = expr(&call.func, shape)?;
            arguments(&callee, ("(", ")"), &list_of(&call.args), shape)?
        }
        Expr::Macro(item) => macro_call(&item.mac, shape)?,
        Expr::Array(list) => array("", &list_of(&list.elems), shape)?,
        Expr::Tuple(list) if list.elems.len() == 1 => format!("({},)", tokens(&list.elems[0])),
        Expr::Tuple(list) => arguments("", ("(", ")"), &list_of(&list.elems), shape)?,
        Expr::Closure(closure) => self::closure(closure, shape)?,
        Expr::Block(block) => block_text(&block.block, shape),
        Expr::Async(block) => {
            let capture = if block.capture.is_some() { "move " } else { "" };
            format!("async {capture}{}", block_text(&block.block, shape))
        }
        Expr::If(value) => if_else(value, shape, false)?,
        Expr::ForLoop(value) => {
            let start = format!("for {} in ", tokens(&value.pat));
            let list = expr(&value.expr, shape.after(width(&start))?.before(2)?)?;
            format!("{start}{list} {}", block_text(&value.body, shape))
        }
        Expr::Match(value) => match_text(value, shape)?,
        Expr::Struct(value) => struct_text(value, shape)?,
        Expr::Reference(value) => {
            let sign = if value.mutability.is_some() {
                "&mut "
            } else {
                "&"
            };
            format!("{sign}{}", expr(&value.expr, shape.after(sign.len())?)?)
        }
        Expr::Unary(value) => {
            let sign = match value.op {
                UnOp::Not(_) => "!",
                UnOp::Neg(_) => "-",
                _ => "*",
            };
            format!("{sign}{}", expr(&value.expr, shape.after(1)?)?)
        }
        Expr::Paren(value) => format!("({})", expr(&value.expr, shape.after(1)?.before(1)?)?),
        Expr::Binary(value) => binary(value, shape)?,
        Expr::Cast(value) => {
            let ty = format!(" as {}", tokens(&value.ty));
            format!("{}{ty}", expr(&value.expr, shape.before(ty.len())?)?)
        }
        Expr::Return(value) => match &value.expr {
            None => "return".into(),
            Some(value) => format!("return {}", expr(value, shape.after(7)?)?),
        },
        Expr::Let(value) => {
            let start = format!("let {} = ", tokens(&value.pat));
            let rest = expr(&value.expr, shape.after(width(&start))?)?;
            format!("{start}{rest}")
        }
        Expr::Assign(value) => {
            let start = format!("{} =", expr(&value.left, shape)?);
            let text = right_side(&value.right, shape.after(width(&start) + 1)?)?;
            format!("{start}{text}")
        }
        Expr::Range(value) => {
            let side = |side: &Option<Box<Expr>>| match side {
                Some(value) => expr(value, shape),
                None => Some(String::new()),
            };
            let dots = match value.limits {
                RangeLimits::HalfOpen(_) => "..",
                RangeLimits::Closed(_) => "..=",
            };
            format!("{}{dots}{}", side(&value.start)?, side(&value.end)?)
        }
        Expr::Index(value) => format!(
            "{}[{}]",
            expr(&value.expr, shape)?,
            expr(&value.index, shape)?
        ),
        other => tokens(other),
    };
    // A text that is too long cannot be helped; anything else can be laid out
    // differently.
    (width(first_line(&text)) <= shape.width || multi(&text)).then_some(text)
}

fn list_of(list: &Punctuated<Expr, Token![,]>) -> Vec<Expr> {
    list.iter().cloned().collect()
}

fn is_simple(value: &Expr) -> bool {
    match value {
        Expr::Lit(_) => true,
        Expr::Path(path) => path.path.segments.len() <= 1,
        Expr::Reference(value) => is_simple(&value.expr),
        Expr::Unary(value) => is_simple(&value.expr),
        Expr::Field(value) => is_simple(&value.base),
        Expr::Cast(value) => is_simple(&value.expr),
        _ => false,
    }
}

/// Whether the last argument may begin on the line of the others.
fn can_overflow(value: &Expr, count: usize) -> bool {
    match value {
        Expr::Block(_) | Expr::Closure(_) | Expr::Async(_) => true,
        Expr::If(_) | Expr::Match(_) => count == 1,
        Expr::Call(_)
        | Expr::MethodCall(_)
        | Expr::Macro(_)
        | Expr::Struct(_)
        | Expr::Tuple(_)
        | Expr::Array(_) => count == 1,
        Expr::Reference(value) => can_overflow(&value.expr, count),
        Expr::Unary(value) => can_overflow(&value.expr, count),
        Expr::Try(value) => can_overflow(&value.expr, count),
        Expr::Cast(value) => can_overflow(&value.expr, count),
        _ => false,
    }
}

fn is_method_call(value: &Expr) -> bool {
    match value {
        Expr::MethodCall(_) => true,
        Expr::Reference(value) => is_method_call(&value.expr),
        Expr::Try(value) => is_method_call(&value.expr),
        Expr::Unary(value) => is_method_call(&value.expr),
        Expr::Cast(value) => is_method_call(&value.expr),
        _ => false,
    }
}

fn is_nested_call(value: &Expr) -> bool {
    match value {
        Expr::Call(_) | Expr::Macro(_) => true,
        Expr::Reference(value) => is_nested_call(&value.expr),
        Expr::Try(value) => is_nested_call(&value.expr),
        Expr::Unary(value) => is_nested_call(&value.expr),
        Expr::Cast(value) => is_nested_call(&value.expr),
        _ => false,
    }
}

thread_local! {
    /// Set while the only argument of a call is tried right behind the `(`:
    /// then no chain in it may go over several lines.
    static ONE_LINE: Cell<bool> = const { Cell::new(false) };
}

fn forcing<T>(one_line: bool, layout: impl FnOnce() -> T) -> T {
    let before = ONE_LINE.replace(one_line);
    let result = layout();
    ONE_LINE.set(before);
    result
}

/// Code that is too long for its place stays as it is. While one line is
/// asked for it fails instead, and the caller tries something else.
fn or_tokens(text: Option<String>, value: &Expr) -> Option<String> {
    text.or_else(|| (!ONE_LINE.get()).then(|| tokens(value)))
}

fn arguments(
    callee: &str,
    (open, close): (&str, &str),
    args: &[Expr],
    shape: Shape,
) -> Option<String> {
    let used = if multi(callee) {
        width(last_line(callee)).saturating_sub(shape.indent)
    } else {
        width(callee)
    };
    if args.is_empty() {
        return Some(format!("{callee}{open}{close}"));
    }
    let nested = shape.block(TAB).before(1)?;
    let one_line = shape
        .after(used)
        .and_then(|shape| shape.after(1))
        .and_then(|shape| shape.before(1));
    let budget = one_line.map_or(0, |shape| shape.width);
    let (last, others) = args.split_last()?;

    // Every argument as it is in a list of lines.
    let nested_text = |value: &Expr| or_tokens(expr(value, nested), value);
    let texts: Option<Vec<String>> = others.iter().map(nested_text).collect();
    let mut texts = texts?;
    let others_width: usize = texts.iter().map(|text| width(text) + 2).sum();
    let short_callee = args.len() == 1 && width(callee) < TAB;

    if (short_callee || can_overflow(last, args.len())) && !texts.iter().any(|text| multi(text)) {
        let place = one_line.and_then(|one_line| {
            if args.len() == 1 && !is_nested_call(last) {
                Some(one_line)
            } else {
                Shape {
                    width: one_line.width.min(CALL),
                    ..one_line
                }
                .after(others_width)
            }
        });
        let one_line_chain = !short_callee && !callee.ends_with('!') && is_method_call(last);
        let overflowed = place.and_then(|place| match last {
            Expr::Closure(closure) => {
                let many = args.iter().filter(|arg| matches!(arg, Expr::Closure(_)));
                (many.count() == 1).then(|| last_closure(closure, place))?
            }
            _ if one_line_chain => forcing(true, || expr(last, place)),
            _ => expr(last, place),
        });
        if let Some(mut last_text) = overflowed {
            let total = others_width + width(first_line(&last_text));
            let first_fits = total <= CALL.min(budget);
            if first_fits && (multi(&last_text) || total <= CALL) {
                if args.len() == 1 && new_lines(&last_text) == 1 {
                    let nested = nested_text(last)?;
                    if !multi(&nested) {
                        last_text = nested;
                        texts.push(last_text);
                        return Some(vertical(callee, open, close, &texts, shape));
                    }
                }
                texts.push(last_text);
                return Some(format!("{callee}{open}{}{close}", texts.join(", ")));
            }
        }
    }
    texts.push(nested_text(last)?);
    let total: usize = texts.iter().map(|text| width(text)).sum::<usize>() + 2 * others.len();
    let flat = !texts.iter().any(|text| multi(text));
    if flat && total <= CALL && total <= budget {
        return Some(format!("{callee}{open}{}{close}", texts.join(", ")));
    }
    // A single argument may use the whole line.
    if flat && args.len() == 1 && total <= budget {
        return Some(format!("{callee}{open}{}{close}", texts.join(", ")));
    }
    Some(vertical(callee, open, close, &texts, shape))
}

fn vertical(callee: &str, open: &str, close: &str, texts: &[String], shape: Shape) -> String {
    let line = new_line(shape.indent + TAB);
    let texts: String = texts.iter().map(|text| format!("{line}{text},")).collect();
    format!("{callee}{open}{texts}{}{close}", new_line(shape.indent))
}

fn macro_call(mac: &syn::Macro, shape: Shape) -> Option<String> {
    let name = format!("{}!", tokens(&mac.path));
    let parser = Punctuated::<Expr, Token![,]>::parse_terminated;
    let Ok(args) = mac.parse_body_with(parser) else {
        return Some(tokens(mac));
    };
    let args = list_of(&args);
    if matches!(mac.delimiter, syn::MacroDelimiter::Bracket(_)) {
        return array(&name, &args, shape);
    }
    let text = macro_arguments(&name, &args, shape)?;
    // Short arguments share a line, except the text of `format!`.
    let first = match name.as_str() {
        "format!" | "print!" | "println!" => 0,
        "assert!" => 1,
        "assert_eq!" | "assert_ne!" => 2,
        _ => return Some(text),
    };
    if multi(&text) && args.len() > first + 1 && args.iter().all(is_simple) {
        let line = new_line(shape.indent + TAB);
        let groups = [&args[..first], &args[first..=first], &args[first + 1..]];
        let groups: Vec<String> = groups
            .into_iter()
            .filter(|group| !group.is_empty())
            .map(|group| group.iter().map(tokens).collect::<Vec<_>>().join(", "))
            .collect();
        return Some(format!(
            "{name}({line}{}{})",
            groups.join(&format!(",{line}")),
            new_line(shape.indent)
        ));
    }
    Some(text)
}

/// Unlike in a call, there is no comma after the last argument of a macro.
fn macro_arguments(name: &str, args: &[Expr], shape: Shape) -> Option<String> {
    let text = arguments(name, ("(", ")"), args, shape)?;
    let end = format!(",{})", new_line(shape.indent));
    Some(match text.strip_suffix(&end) {
        Some(start) => format!("{start}{})", new_line(shape.indent)),
        None => text,
    })
}

fn array(name: &str, items: &[Expr], shape: Shape) -> Option<String> {
    if items.len() < 2 {
        return arguments(name, ("[", "]"), items, shape);
    }
    let nested = shape.block(TAB).before(1)?;
    let budget = shape.width.checked_sub(width(name) + 2)?;
    let texts = items.iter().map(|item| or_tokens(expr(item, nested), item));
    let texts: Vec<String> = texts.collect::<Option<_>>()?;
    let total: usize = texts.iter().map(|text| width(text)).sum::<usize>() + 2 * (texts.len() - 1);
    let flat = !texts.iter().any(|text| multi(text));
    if flat && total <= ARRAY && total <= budget {
        return Some(format!("{name}[{}]", texts.join(", ")));
    }
    if items.iter().all(is_simple) && texts.iter().all(|text| width(text) <= 10) {
        let mut out = format!("{name}[");
        let mut used = MAX;
        for text in &texts {
            if used + 1 + width(text) + 1 >= MAX {
                out.push_str(&new_line(shape.indent + TAB));
                used = shape.indent + TAB;
            } else {
                out.push(' ');
                used += 1;
            }
            out.push_str(text);
            out.push(',');
            used += width(text) + 1;
        }
        out.push_str(&new_line(shape.indent));
        out.push(']');
        return Some(out);
    }
    Some(vertical(name, "[", "]", &texts, shape))
}

fn struct_text(value: &syn::ExprStruct, shape: Shape) -> Option<String> {
    let name = tokens(&value.path);
    let rest = value
        .rest
        .as_deref()
        .map(|rest| format!("..{}", tokens(rest)));
    if value.fields.is_empty() && rest.is_none() {
        return Some(format!("{name} {{}}"));
    }
    let inner = shape.block(TAB).before(1)?;
    let mut fields: Vec<String> = Vec::new();
    for field in &value.fields {
        let syn::Member::Named(member) = &field.member else {
            return Some(tokens(value));
        };
        if field.colon_token.is_none() {
            fields.push(member.to_string());
            continue;
        }
        let start = format!("{member}: ");
        let text = inner
            .after(width(&start))
            .and_then(|shape| expr(&field.expr, shape));
        fields.push(match text {
            Some(text) => format!("{start}{text}"),
            None => format!("{start}{}", tokens(&field.expr)),
        });
    }
    let all: Vec<String> = fields.iter().cloned().chain(rest.clone()).collect();
    let line = all.join(", ");
    if !multi(&line) && width(&line) <= STRUCT && width(&name) + width(&line) + 4 <= shape.width {
        return Some(format!("{name} {{ {line} }}"));
    }
    let start = new_line(shape.indent + TAB);
    let mut out = format!("{name} {{");
    for field in fields {
        out.push_str(&format!("{start}{field},"));
    }
    if let Some(rest) = rest {
        out.push_str(&format!("{start}{rest}"));
    }
    out.push_str(&new_line(shape.indent));
    out.push('}');
    Some(out)
}

fn block_text(block: &Block, shape: Shape) -> String {
    if block.stmts.is_empty() {
        "{}".into()
    } else {
        format!("{{{}", forcing(false, || block_end(block, shape.indent)))
    }
}

/// The value of a block that has nothing else in it.
fn only_value(block: &Block) -> Option<&Expr> {
    match block.stmts.as_slice() {
        [Stmt::Expr(value, None)] => Some(value),
        _ => None,
    }
}

fn if_else(value: &syn::ExprIf, shape: Shape, statement: bool) -> Option<String> {
    let other = value.else_branch.as_ref().map(|(_, other)| &**other);
    if !statement {
        if let (Some(then), Some(Expr::Block(other))) = (only_value(&value.then_branch), other) {
            if let Some(other) = only_value(&other.block) {
                let wide = Shape::new(0);
                let line = format!(
                    "if {} {{ {} }} else {{ {} }}",
                    expr(&value.cond, wide)?,
                    expr(then, wide)?,
                    expr(other, wide)?
                );
                if !multi(&line) && width(&line) <= IF_ELSE && width(&line) <= shape.width {
                    return Some(line);
                }
            }
        }
    }
    let condition = expr(&value.cond, shape.after(3)?.before(2)?)?;
    let open = before_brace(&condition, shape);
    let mut out = format!(
        "if {condition}{open}{}",
        block_text(&value.then_branch, shape)
    );
    match other {
        None => {}
        Some(Expr::If(next)) => {
            out.push_str(" else ");
            out.push_str(&if_else(next, shape, true)?);
        }
        Some(Expr::Block(block)) => {
            out.push_str(" else ");
            out.push_str(&block_text(&block.block, shape));
        }
        Some(_) => return Some(tokens(value)),
    }
    Some(out)
}

/// The `{` after something that goes over several lines has its own line,
/// unless there are only brackets before it.
fn before_brace(text: &str, shape: Shape) -> String {
    match multi(text) && !closes(text) {
        true => new_line(shape.indent),
        false => " ".into(),
    }
}

fn match_text(value: &syn::ExprMatch, shape: Shape) -> Option<String> {
    let inner = shape.block(TAB);
    let subject = expr(&value.expr, shape.after(6)?.before(2)?)?;
    let open = before_brace(&subject, shape);
    let mut out = format!("match {subject}{open}{{");
    for arm in &value.arms {
        let pattern = pattern(&arm.pat, inner);
        let guard = match &arm.guard {
            Some((_, guard)) => format!(
                " if {}",
                expr(guard, Shape::new(0)).unwrap_or_else(|| tokens(guard))
            ),
            None => String::new(),
        };
        let start = format!("{pattern}{guard} =>");
        let line = new_line(inner.indent);
        let body = match &*arm.body {
            Expr::Block(block) => match only_value(&block.block) {
                Some(value) => value,
                None => {
                    let text = block_text(&block.block, inner);
                    out.push_str(&format!("{line}{start} {text}"));
                    continue;
                }
            },
            other => other,
        };
        let used = width(last_line(&start));
        let used = if multi(&start) {
            used.saturating_sub(inner.indent)
        } else {
            used
        };
        let place = inner.after(used + 1).and_then(|shape| shape.before(1));
        let same = place.and_then(|place| expr(body, place).filter(|text| fits(text, place)));
        let next_shape = inner.block(TAB);
        let next = expr(body, next_shape).filter(|text| fits(text, next_shape));
        let extends = matches!(
            body,
            Expr::Call(_)
                | Expr::MethodCall(_)
                | Expr::Macro(_)
                | Expr::Struct(_)
                | Expr::Tuple(_)
                | Expr::Array(_)
        );
        let block_like = matches!(body, Expr::Match(_) | Expr::Closure(_) | Expr::Async(_));
        let text = match (same, next) {
            (Some(same), _) if !multi(&same) || block_like => format!("{start} {same},"),
            (Some(same), Some(next)) if next_is_better(&same, &next) || !extends => {
                braces(&start, &next, inner)
            }
            (Some(same), _) => format!("{start} {same},"),
            (None, Some(next)) => braces(&start, &next, inner),
            (None, None) => format!("{start} {},", tokens(body)),
        };
        out.push_str(&format!("{line}{text}"));
    }
    out.push_str(&new_line(shape.indent));
    out.push('}');
    Some(out)
}

fn braces(start: &str, body: &str, shape: Shape) -> String {
    format!(
        "{start} {{{}{body}{}}}",
        new_line(shape.indent + TAB),
        new_line(shape.indent)
    )
}

fn pattern(pat: &Pat, shape: Shape) -> String {
    let Pat::Or(or) = pat else {
        return tokens(pat);
    };
    let cases: Vec<String> = or.cases.iter().map(tokens).collect();
    let line = cases.join(" | ");
    if width(&line) + 5 <= shape.width {
        line
    } else {
        cases.join(&format!("{}| ", new_line(shape.indent)))
    }
}

// Closures

fn closure_start(closure: &syn::ExprClosure) -> String {
    let inputs: Vec<String> = closure.inputs.iter().map(tokens).collect();
    let output = match &closure.output {
        syn::ReturnType::Default => String::new(),
        syn::ReturnType::Type(_, ty) => format!(" -> {}", tokens(ty)),
    };
    format!(
        "{}{}|{}|{output}",
        if closure.asyncness.is_some() {
            "async "
        } else {
            ""
        },
        if closure.capture.is_some() {
            "move "
        } else {
            ""
        },
        inputs.join(", ")
    )
}

fn closure_body(closure: &syn::ExprClosure) -> &Expr {
    match (&*closure.body, &closure.output) {
        (Expr::Block(block), syn::ReturnType::Default) => {
            only_value(&block.block).unwrap_or(&closure.body)
        }
        (body, _) => body,
    }
}

fn closure(closure: &syn::ExprClosure, shape: Shape) -> Option<String> {
    let start = closure_start(closure);
    let place = shape.after(width(&start) + 1)?;
    let body = closure_body(closure);
    if let Expr::Block(block) = body {
        return Some(format!("{start} {}", block_text(&block.block, shape)));
    }
    if !matches!(body, Expr::If(_)) {
        let may_spread = matches!(body, Expr::Match(_) | Expr::Async(_) | Expr::Struct(_));
        let text = expr(body, place).filter(|text| may_spread || !multi(text));
        if let Some(text) = text {
            return Some(format!("{start} {text}"));
        }
    }
    let inner = shape.block(TAB);
    let text = forcing(false, || match body {
        Expr::If(value) => if_else(value, inner, true),
        other => expr(other, inner),
    });
    Some(braces(&start, &text?, shape))
}

/// A closure as the last argument, where an `if` goes into a block.
fn last_closure(closure: &syn::ExprClosure, shape: Shape) -> Option<String> {
    self::closure(closure, shape)
}

// Operators

fn operator(op: &BinOp) -> (u8, String) {
    let level = match op {
        BinOp::Mul(_) | BinOp::Div(_) | BinOp::Rem(_) => 5,
        BinOp::Add(_) | BinOp::Sub(_) => 4,
        BinOp::And(_) => 2,
        BinOp::Or(_) => 1,
        BinOp::Eq(_) | BinOp::Ne(_) | BinOp::Lt(_) | BinOp::Le(_) | BinOp::Gt(_) | BinOp::Ge(_) => {
            3
        }
        _ => 0,
    };
    (level, tokens(op))
}

fn binary(value: &syn::ExprBinary, shape: Shape) -> Option<String> {
    let level = operator(&value.op).0;
    // `a && b && c` is one list of three.
    let mut parts: Vec<(&Expr, String)> = Vec::new();
    let mut value = value;
    loop {
        parts.push((&value.right, operator(&value.op).1));
        match &*value.left {
            Expr::Binary(left) if operator(&left.op).0 == level && level != 3 => value = left,
            left => {
                parts.push((left, String::new()));
                break;
            }
        }
    }
    parts.reverse();
    let line = parts
        .iter()
        .map(|(part, _)| expr(part, Shape::new(0)))
        .collect::<Option<Vec<_>>>();
    if let Some(texts) = line {
        let mut out = texts[0].clone();
        for (text, (_, op)) in texts.iter().zip(&parts).skip(1) {
            out.push_str(&format!(" {op} {text}"));
        }
        if !multi(&out) && width(&out) <= shape.width {
            return Some(out);
        }
    }
    let inner = shape.block(TAB);
    let mut out = expr(parts[0].0, shape)?;
    for (part, op) in &parts[1..] {
        let text = expr(part, inner.after(op.len() + 1)?)?;
        out.push_str(&format!("{}{op} {text}", new_line(inner.indent)));
    }
    Some(out)
}

// Chains

/// One link of `a.b(c).await?`, with the `?` after it.
struct Link<'a> {
    kind: LinkKind<'a>,
    tries: usize,
}

enum LinkKind<'a> {
    Method(&'a syn::ExprMethodCall),
    Plain(String),
}

impl Link<'_> {
    fn text(&self, shape: Shape) -> Option<String> {
        let tries = "?".repeat(self.tries);
        let text = match &self.kind {
            LinkKind::Plain(name) => format!(".{name}"),
            LinkKind::Method(call) => {
                let types = call.turbofish.as_ref().map(tokens).unwrap_or_default();
                arguments(
                    &format!(".{}{types}", call.method),
                    ("(", ")"),
                    &list_of(&call.args),
                    shape.before(self.tries)?,
                )?
            }
        };
        if width(first_line(&text)) + self.tries > shape.width && !multi(&text) {
            return None;
        }
        Some(format!("{text}{tries}"))
    }
}

fn chain(value: &Expr, shape: Shape) -> Option<String> {
    let mut links = Vec::new();
    let mut parent = value;
    let mut tries = 0;
    loop {
        match parent {
            Expr::Try(value) => {
                tries += 1;
                parent = &value.expr;
                continue;
            }
            Expr::MethodCall(call) => {
                links.push(Link {
                    kind: LinkKind::Method(call),
                    tries,
                });
                parent = &call.receiver;
            }
            Expr::Field(field) => {
                links.push(Link {
                    kind: LinkKind::Plain(tokens(&field.member)),
                    tries,
                });
                parent = &field.base;
            }
            Expr::Await(value) => {
                links.push(Link {
                    kind: LinkKind::Plain("await".into()),
                    tries,
                });
                parent = &value.base;
            }
            _ => break,
        }
        tries = 0;
    }
    links.reverse();
    let count = links.len();
    let mut root = format!("{}{}", expr(parent, shape)?, "?".repeat(tries));
    if count == 0 {
        return Some(root);
    }
    let mut ends_with_block = multi(&root);
    let mut links = links.as_slice();
    // A short start such as `app` takes the next link with it.
    while width(&root) <= TAB.saturating_sub(shape.offset) && !multi(&root) && !links.is_empty() {
        let Some(text) = links[0].text(shape.after(width(&root))?) else {
            break;
        };
        root.push_str(&text);
        ends_with_block = closes(&root);
        links = &links[1..];
    }
    let Some((last, others)) = links.split_last() else {
        return Some(root);
    };
    let inner = if ends_with_block {
        shape.block(0)
    } else {
        shape.block(TAB)
    };
    let mut texts = vec![root];
    for link in others {
        texts.push(link.text(inner)?);
    }

    let extends = ends_with_block && closes(&texts[0]);
    let before = if extends {
        width(last_line(&texts[0]))
    } else {
        texts.iter().map(|text| width(text)).sum()
    } + last.tries;
    let budget = if count == 1 {
        shape.width
    } else {
        shape.width.min(CHAIN)
    }
    .saturating_sub(before);
    let on_one_line = !texts.iter().any(|text| multi(text)) && budget > 0;
    let overhead = MAX.saturating_sub(shape.indent + shape.offset + shape.width);
    let on_its_own = last.text(inner.before(overhead + last.tries)?);
    let mut single = false;
    let mut last_text = None;
    if on_one_line || extends {
        let place = Shape {
            width: shape.width.saturating_sub(before + last.tries),
            offset: shape.offset + before,
            ..shape
        };
        if let Some(text) = last.text(place) {
            let fits = width(first_line(&text)) <= budget;
            let lines_here = lines(&text);
            if fits && lines_here >= 5 {
                last_text = Some(text);
                single = on_one_line;
            } else {
                match on_its_own.clone() {
                    Some(own) if !fits => last_text = Some(own),
                    Some(own) if lines(&own) < lines_here => last_text = Some(own),
                    _ => {
                        last_text = Some(text);
                        single = fits && on_one_line;
                    }
                }
            }
        }
    }
    texts.push(last_text.or(on_its_own)?);
    let joint = if single {
        String::new()
    } else {
        new_line(inner.indent)
    };
    let text = texts.join(&joint);
    (!ONE_LINE.get() || !multi(&text) || single).then_some(text)
}

/// Whether the last line has only closing brackets.
fn closes(text: &str) -> bool {
    multi(text)
        && last_line(text)
            .chars()
            .all(|c| matches!(c, ')' | ']' | '}' | '?' | '>') || c.is_whitespace())
}

// Everything short

/// Types, patterns, paths and other code that stays on one line.
fn tokens(part: impl ToTokens) -> String {
    let mut out = String::new();
    write_tokens(part.to_token_stream(), &mut out);
    out
}

fn write_tokens(stream: TokenStream, out: &mut String) {
    let mut before = Before::Start;
    let mut angles = 0_usize;
    let list: Vec<TokenTree> = stream.into_iter().collect();
    for (index, token) in list.iter().enumerate() {
        let now = match token {
            TokenTree::Ident(ident) => {
                if matches!(before, Before::Word) {
                    out.push(' ');
                }
                out.push_str(&ident.to_string());
                Before::Word
            }
            TokenTree::Literal(literal) => {
                if matches!(before, Before::Word) {
                    out.push(' ');
                }
                out.push_str(&literal.to_string());
                Before::Word
            }
            TokenTree::Group(group) => {
                let mut inner = String::new();
                write_tokens(group.stream(), &mut inner);
                let inner = inner.trim_end_matches(',');
                match group.delimiter() {
                    Delimiter::Parenthesis => {
                        if matches!(before, Before::Word)
                            && matches!(&list[index - 1], TokenTree::Ident(word) if ["in", "mut", "return", "as"].contains(&word.to_string().as_str()))
                        {
                            out.push(' ');
                        }
                        out.push_str(&format!("({inner})"));
                    }
                    Delimiter::Bracket if out.ends_with("'static") => {
                        out.push_str(&format!(" [{inner}]"));
                    }
                    Delimiter::Bracket => out.push_str(&format!("[{inner}]")),
                    Delimiter::Brace => {
                        if !out.is_empty() && !out.ends_with([' ', ':']) {
                            out.push(' ');
                        }
                        if inner.is_empty() {
                            out.push_str("{}");
                        } else {
                            out.push_str(&format!("{{ {inner} }}"));
                        }
                    }
                    Delimiter::None => out.push_str(inner),
                }
                Before::Word
            }
            TokenTree::Punct(punct) => {
                let c = punct.as_char();
                let joined = punct.spacing() == Spacing::Joint;
                let after_joint = matches!(before, Before::Joint);
                match c {
                    ',' | ';' => {
                        out.push(c);
                        if index + 1 < list.len() {
                            out.push(' ');
                        }
                    }
                    ':' if joined => out.push(':'),
                    ':' if after_joint => {
                        out.push(':');
                        before = Before::Path;
                        continue;
                    }
                    ':' => out.push_str(": "),
                    '<' if angles > 0 || !matches!(before, Before::Space) => {
                        angles += 1;
                        out.push('<');
                    }
                    '>' if angles > 0 && !after_joint => {
                        angles -= 1;
                        out.push('>');
                        before = Before::Word;
                        continue;
                    }
                    '&' | '*' | '?' | '#' | '!' | '\'' | '.' => {
                        let word = matches!(before, Before::Word);
                        if word && (c == '&' || c == '*') && !out.ends_with(['<', '(']) {
                            out.push(' ');
                        }
                        out.push(c);
                    }
                    '=' | '>' | '-' | '+' | '|' | '/' | '%' | '<' => {
                        if !after_joint && !out.ends_with(' ') && !out.is_empty() {
                            out.push(' ');
                        }
                        out.push(c);
                        if !joined {
                            out.push(' ');
                        }
                    }
                    other => out.push(other),
                }
                if joined && c != '\'' {
                    Before::Joint
                } else {
                    Before::Space
                }
            }
        };
        before = now;
    }
    let end = out.trim_end().len();
    out.truncate(end);
}

#[derive(Clone, Copy)]
enum Before {
    Start,
    Word,
    /// After `::`.
    Path,
    /// The first half of `::` or `->`.
    Joint,
    Space,
}
