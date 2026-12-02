// fmt -- the formatter of .jfs scripts
//
//   format(src) -> Result<String, Vec<Diagnostic>>   the script laid out anew, two blanks per
//                                level; the syntax errors when it does not parse (it is left
//                                as it is then)
//   format_with(src, unit)       the same with another unit of indentation ("    ", "\t")
//
// The layout: one statement per line (`;` between statements becomes a line break, the
// statements of a one-line block get lines of their own, `}` a line of its own; an empty
// block stays `{}`), the `{` of a block on the line of what it belongs to, `else` and `catch`
// after the `}` before them; indentation by the open brackets (one level per line that leaves
// brackets open, a closing bracket at a line's start back at the level of the line that
// opened it) and one more level for a line that continues a statement (`.map(f)`, `&& b`,
// the value after `=`).  Blanks: around binary operators and `=`, after `,` and the `:` of a
// map, between words; none inside ( ) [ ] and map braces, around `.` and `..`, after a unary
// operator, before the ( of a call and the [ of an index.  (S3) Around the ? and the : of a
// conditional (a : is the conditional's when a ? at its bracket level waits for one; the : of
// a named argument and of a map pattern get one blank after them), none after the ... of a
// rest; patterns, defaults (`b = 2`), named arguments and comprehensions are laid out like
// the expressions they look like.  Inside expressions the line breaks of the source stay
// (they are where the author broke a long list or chain); a line that starts with ? or : is
// one more level in, as a continued statement.  (S7) Type annotations as TypeScript's formatters
// write them: `name: T`, `name?: T`, `): T {`, `list<T>`, `A | B`.
// Comments stay where they are: a comment after code on its line one blank after it, a
// comment on its own line at the level of the code around it, /* */ over several lines as
// written; blank lines stay, at most one in a row (none at the start of a block or the file,
// none before a `}`).  Strings and numbers keep their text.  The result ends with a line
// break when the source did.  Inside ${..} of a string nothing is broken into lines.
// Safety: the formatted source is parsed again and its tree compared with the original's
// (ast::Program::sexpr); a difference is an error instead of a changed program, so the
// compiled code of the result always equals the original's.  format is idempotent.

use alloc::string::String;
use alloc::vec::Vec;

use crate::ast::*;
use crate::lex::{self, Tok, TokKind};
use crate::Diagnostic;

/// see the module comment
pub fn format(src: &str) -> Result<String, Vec<Diagnostic>> {
    format_with(src, "  ")
}

/// what an open bracket is
#[derive(Clone, Copy, PartialEq, Eq)]
enum Open {
    Block,
    Paren,
    Bracket,
    Map,
    Interp,
}

/// the places the tree tells: statement starts, block braces, (S7) the tokens of types
struct Marks {
    types: Vec<TypeMark>,
    stmts: Vec<u32>,
    /// (the `{`, the `}`) of every block, by the `{`
    blocks: Vec<(u32, u32)>,
    closes: Vec<u32>,
}

impl Marks {
    fn stmt(&self, at: u32) -> bool {
        self.stmts.binary_search(&at).is_ok()
    }
    fn open(&self, at: u32) -> bool {
        self.blocks.binary_search_by_key(&at, |b| b.0).is_ok()
    }
    fn close(&self, at: u32) -> bool {
        self.closes.binary_search(&at).is_ok()
    }
    fn ty(&self, at: u32) -> Option<MarkKind> {
        mark_at(&self.types, at)
    }
    /// the `{` of the block whose `}` is at `at`
    fn open_of(&self, at: u32) -> Option<u32> {
        self.blocks.iter().find(|b| b.1 == at).map(|b| b.0)
    }
}

fn mark_block(b: &Block, m: &mut Marks) {
    m.blocks.push((b.span.start, b.span.end.saturating_sub(1)));
    m.closes.push(b.span.end.saturating_sub(1));
}

/// the statement starts and the blocks of every statement and expression (fn literals in
/// arguments, (S3) defaults and comprehensions included)
fn mark(stmts: &[Stmt], m: &mut Marks) {
    visit(stmts, &mut |n| match n {
        Node::Stmt(s) => {
            m.stmts.push(s.span.start);
            match &s.kind {
                StmtKind::Fn(f) => mark_block(&f.body, m),
                StmtKind::If { arms, els } => {
                    for (_, b) in arms {
                        mark_block(b, m);
                    }
                    if let Some(b) = els {
                        mark_block(b, m);
                    }
                }
                StmtKind::While { body, .. } | StmtKind::For { body, .. } => mark_block(body, m),
                StmtKind::Try { body, catch, .. } => {
                    mark_block(body, m);
                    mark_block(catch, m);
                }
                StmtKind::Block(b) => mark_block(b, m),
                _ => {}
            }
        }
        Node::Expr(Expr { kind: ExprKind::Fn(f), .. }) => mark_block(&f.body, m),
        _ => {}
    });
}

/// a token that may end an operand (a `-` after it is binary)
fn operand_end(k: TokKind) -> bool {
    matches!(k, TokKind::Ident | TokKind::Int | TokKind::Float | TokKind::Str | TokKind::StrTail | TokKind::True | TokKind::False | TokKind::Nil | TokKind::RParen | TokKind::RBracket | TokKind::RBrace)
}

struct Out<'a> {
    src: &'a str,
    unit: &'a str,
    s: String,
    /// at the start of a line (nothing written on it yet)
    bol: bool,
    /// the level of the current line
    level: usize,
}

impl Out<'_> {
    /// end the current line (nothing at the start of one)
    fn newline(&mut self) {
        if self.bol {
            return;
        }
        while self.s.ends_with(' ') {
            self.s.pop();
        }
        self.s.push('\n');
        self.bol = true;
    }

    fn blank(&mut self) {
        if !self.s.is_empty() && !self.s.ends_with("\n\n") {
            self.s.push('\n');
        }
    }

    fn start(&mut self, level: usize) {
        if self.bol {
            for _ in 0..level {
                self.s.push_str(self.unit);
            }
            self.level = level;
            self.bol = false;
        }
    }

    fn put(&mut self, t: &str) {
        self.s.push_str(t);
    }

    fn text(&self, t: &Tok) -> &str {
        &self.src[t.start as usize..t.end as usize]
    }
}

/// see the module comment
pub fn format_with(src: &str, unit: &str) -> Result<String, Vec<Diagnostic>> {
    let prog = crate::parse("", src)?;
    let mut m = Marks { types: prog.types.clone(), stmts: Vec::new(), blocks: Vec::new(), closes: Vec::new() };
    mark(&prog.body, &mut m);
    m.stmts.sort_unstable();
    m.stmts.dedup();
    m.blocks.sort_unstable();
    m.closes.sort_unstable();
    let (mut toks, _) = lex::lex(src);
    lex::split_ge(&mut toks, &m.types);
    let mut o = Out { src, unit, s: String::with_capacity(src.len() + src.len() / 8), bol: true, level: 0 };
    let mut stack: Vec<(Open, usize)> = Vec::new();
    // (S3) the ? of conditionals not yet met by their : at each bracket level (the top first):
    // that : gets blanks around it, a map's or a named argument's only one after it
    let mut conds: Vec<u32> = alloc::vec![0];
    // the last significant token written and whether it was a unary operator, the line breaks
    // since what was written last, a // comment that ends the line, a comment written last
    let mut prev: Option<Tok> = None;
    let mut prev_unary = false;
    let mut nls = 0usize;
    let mut force_nl = false;
    let mut after_comment = false;
    for t in &toks {
        match t.kind {
            TokKind::Space | TokKind::Eof | TokKind::Semi => continue,
            TokKind::Newline => {
                nls += 1;
                continue;
            }
            _ => {}
        }
        let interp = stack.iter().any(|x| x.0 == Open::Interp);
        let inner = stack.last().map_or(0, |x| x.1 + 1);
        if t.kind == TokKind::Comment {
            let text = o.text(t).trim_end().replace("\r\n", "\n");
            let own = nls > 0 || o.s.is_empty();
            if own && !interp {
                o.newline();
                if nls >= 2 && prev.is_some_and(|p| !(p.kind == TokKind::LBrace && m.open(p.start))) {
                    o.blank();
                }
                o.start(inner);
            } else if o.bol {
                o.start(inner);
            } else {
                o.put(" ");
            }
            o.put(&text);
            force_nl = text.starts_with("//");
            after_comment = true;
            nls = 0;
            continue;
        }
        let k = t.kind;
        let is_stmt = m.stmt(t.start);
        // (S7) the : and ? of an annotation are no conditional's
        let of_type = m.ty(t.start);
        let cond_colon = k == TokKind::Colon && of_type.is_none() && conds.last().is_some_and(|c| *c > 0);
        match k {
            TokKind::Question if of_type.is_none() => {
                if let Some(c) = conds.last_mut() {
                    *c += 1;
                }
            }
            TokKind::Colon if cond_colon => {
                if let Some(c) = conds.last_mut() {
                    *c -= 1;
                }
            }
            _ => {}
        }
        let p_open = prev.is_some_and(|p| p.kind == TokKind::LBrace && m.open(p.start));
        let t_close = k == TokKind::RBrace && m.close(t.start);
        let empty = t_close && prev.is_some_and(|p| m.open_of(t.start) == Some(p.start));
        let joined = (k == TokKind::LBrace && m.open(t.start)) || (matches!(k, TokKind::Else | TokKind::Catch) && prev.is_some_and(|p| p.kind == TokKind::RBrace));
        // a line break before t?
        let nl = if force_nl {
            true
        } else if prev.is_none() {
            // (after comments at the start)
            nls > 0 && !o.s.is_empty()
        } else if interp || empty {
            false
        } else if is_stmt || p_open || t_close {
            true
        } else if joined {
            false
        } else {
            nls > 0
        };
        if nl {
            o.newline();
            if nls >= 2 && !p_open && !t_close {
                o.blank();
            }
        }
        if interp && prev.is_some() && is_stmt && !p_open {
            // statements inside ${..} stay on the line
            o.put(";");
        }
        // the level of a line that starts here
        if o.bol {
            let closer = matches!(k, TokKind::RParen | TokKind::RBracket | TokKind::RBrace);
            let level = if closer {
                stack.last().map_or(0, |x| x.1)
            } else {
                let stmt_cx = stack.last().is_none_or(|x| x.0 == Open::Block);
                let cont = stmt_cx && !is_stmt && !matches!(k, TokKind::Else | TokKind::Catch) && prev.is_some();
                inner + cont as usize
            };
            o.start(level);
        } else if after_comment || cond_colon || prev.is_some_and(|p| space(&p, t, &m, prev_unary, interp, empty)) {
            o.put(" ");
        }
        force_nl = false;
        after_comment = false;
        let text = String::from(o.text(t));
        o.put(&text);
        nls = 0;
        prev_unary = k == TokKind::Not || (k == TokKind::Minus && (is_stmt || prev.is_none_or(|p| !operand_end(p.kind))));
        // the brackets
        match k {
            TokKind::LBrace => stack.push((if m.open(t.start) { Open::Block } else { Open::Map }, o.level)),
            TokKind::LParen => stack.push((Open::Paren, o.level)),
            TokKind::LBracket => stack.push((Open::Bracket, o.level)),
            TokKind::StrHead => stack.push((Open::Interp, o.level)),
            TokKind::RBrace | TokKind::RParen | TokKind::RBracket | TokKind::StrTail => {
                stack.pop();
            }
            _ => {}
        }
        match k {
            TokKind::LBrace | TokKind::LParen | TokKind::LBracket | TokKind::StrHead => conds.push(0),
            TokKind::RBrace | TokKind::RParen | TokKind::RBracket | TokKind::StrTail if conds.len() > 1 => {
                conds.pop();
            }
            _ => {}
        }
        prev = Some(*t);
    }
    // the end: a line break when the source ended with one
    while o.s.ends_with(' ') || o.s.ends_with('\n') {
        o.s.pop();
    }
    if src.ends_with('\n') && !o.s.is_empty() {
        o.s.push('\n');
    }
    // the safety net: the same tree
    match crate::parse("", &o.s) {
        Ok(p2) if p2.sexpr() == prog.sexpr() => Ok(o.s),
        _ => Err(alloc::vec![Diagnostic {
            line: 1,
            col: 1,
            end_col: 2,
            error: true,
            msg: String::from(t!("Der Formatierer hätte die Bedeutung des Skripts geändert; es bleibt, wie es ist")),
            file: String::new(),
        }]),
    }
}

/// a blank between token p and token t on one line (p_unary: p is a unary operator)
fn space(p: &Tok, t: &Tok, m: &Marks, p_unary: bool, interp: bool, empty: bool) -> bool {
    use TokKind::*;
    let (pk, tk) = (p.kind, t.kind);
    let p_block_open = pk == LBrace && m.open(p.start);
    let t_block_open = tk == LBrace && m.open(t.start);
    let t_close = tk == RBrace && m.close(t.start);
    if empty {
        return false;
    }
    // inside ${..}: a block keeps its statements on the line, blanks inside its braces
    if interp && (p_block_open || t_close) {
        return true;
    }
    if matches!(pk, StrHead | StrMid) || matches!(tk, StrMid | StrTail) {
        return false;
    }
    if matches!(tk, Comma | RParen | RBracket | Dot | Colon | DotDot) || (tk == RBrace && !t_close) {
        return false;
    }
    // (S7) a? and the < > of a type
    if (matches!(tk, Question | Lt | Gt) && m.ty(t.start).is_some()) || (pk == Lt && m.ty(p.start).is_some()) {
        return false;
    }
    if matches!(pk, LParen | LBracket | Dot | DotDot | DotDotDot) || (pk == LBrace && !p_block_open) || p_unary {
        return false;
    }
    if t_block_open {
        return true;
    }
    match tk {
        LParen => !matches!(pk, Ident | RParen | RBracket | Str | StrTail | Fn),
        LBracket => !matches!(pk, Ident | RParen | RBracket | Str | StrTail | RBrace),
        _ => true,
    }
}
