//! C、C++ 和 CUDA 里语法不认识、但跳过去就能看懂后面内容的写法。
//!
//! 遇到看不懂的词，解析常把后面一大段、甚至整个文件都当成错误，高亮、大纲和固定的函数头
//! 就都乱了。所以先把这些词挖掉再解析，挖掉的部分按文字上色。

use super::c::is_cpp_keyword;
use super::HighlightKind;
use std::ops::Range;

/// 要跳过的部分，按位置排好，互不重叠。
pub(super) fn skipped(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut tokens = Tokens::new(text);
    while let Some(token) = tokens.next() {
        if token.starts_line && token.kind == TokenKind::Symbol(b'#') {
            let end = tokens.end_of_directive();
            if text[token.range.end..end]
                .trim_start()
                .starts_with("pragma")
            {
                found.push(token.range.start..end);
            }
            tokens.at = end;
            continue;
        }
        let skip = match &text[token.range.clone()] {
            "__align__" | "__cluster_dims__" => tokens.argument_list().map(|arguments| {
                let start = token.range.start;
                start..arguments.end
            }),
            "asm" | "__asm" | "__asm__" => tokens.asm_operands(),
            "class" | "struct" => tokens.type_export_macro(),
            // `unsigned(x)` 去掉类型后是普通的括号；`unsigned(*f)` 是函数指针，不动。
            "unsigned" | "signed" | "long" | "short" => {
                let next = &text.as_bytes()[token.range.end..];
                let is_cast = next.len() > 1 && next[0] == b'(' && !matches!(next[1], b'*' | b')');
                is_cast.then(|| token.range.clone())
            }
            _ if token.starts_line => tokens.function_export_macro(&token),
            _ => None,
        };
        if let Some(skip) = skip {
            tokens.at = skip.end;
            found.push(skip);
        }
    }
    found
}

/// 给跳过的一段上色，位置从这一段的开头算起。
pub(super) fn classify(skipped: &str) -> Vec<(Range<usize>, HighlightKind)> {
    if skipped.starts_with('#') {
        return vec![(0..skipped.len(), HighlightKind::Macro)];
    }
    let color = |token: Token| {
        let text = &skipped[token.range.clone()];
        let kind = match token.kind {
            TokenKind::Comment => HighlightKind::Comment,
            TokenKind::String => HighlightKind::String,
            TokenKind::Symbol(_) => return None,
            TokenKind::Word if text.starts_with(|ch: char| ch.is_ascii_digit()) => {
                HighlightKind::Number
            }
            TokenKind::Word if is_cpp_keyword(text) || text.starts_with("__") => {
                HighlightKind::Keyword
            }
            TokenKind::Word if is_macro_name(text) => HighlightKind::Macro,
            TokenKind::Word => return None,
        };
        Some((token.range, kind))
    };
    Tokens::new(skipped).filter_map(color).collect()
}

/// 宏的名字通常全部大写，前面可以有下划线；一个字母的多半是模板参数。
fn is_macro_name(word: &str) -> bool {
    let word = word.trim_start_matches('_');
    let is_upper = |ch: char| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_';
    word.len() > 1
        && word.starts_with(|ch: char| ch.is_ascii_uppercase())
        && word.chars().all(is_upper)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TokenKind {
    /// 名字、关键字或数字。
    Word,
    String,
    Comment,
    Symbol(u8),
}

#[derive(Debug, Clone)]
struct Token {
    kind: TokenKind,
    range: Range<usize>,
    /// 是这一行的第一个。
    starts_line: bool,
}

/// 把代码粗略地切成一个个词，分得清注释和字符串就够了。
#[derive(Clone)]
struct Tokens<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Tokens<'a> {
    fn new(text: &'a str) -> Self {
        Self { text, at: 0 }
    }

    fn word(&self, token: &Token) -> Option<&'a str> {
        (token.kind == TokenKind::Word).then(|| &self.text[token.range.clone()])
    }

    /// 预处理指令到哪里结束。行尾的反斜杠接着下一行，后面的注释不算。
    fn end_of_directive(&self) -> usize {
        let mut end = self.at;
        for line in self.text[self.at..].split_inclusive('\n') {
            if let Some(comment) = line.find("//") {
                return end + line[..comment].trim_end().len();
            }
            let content = line.trim_end();
            if !content.ends_with('\\') {
                return end + content.len();
            }
            end += line.len();
        }
        end
    }

    /// 紧接着的一对括号。
    fn argument_list(&self) -> Option<Range<usize>> {
        let mut tokens = self.clone();
        let open = tokens.next()?;
        if open.kind != TokenKind::Symbol(b'(') {
            return None;
        }
        let close = tokens.close_parenthesis(|_| {})?;
        Some(open.range.start..close.range.end)
    }

    /// 左括号已经读过，找到和它配对的右括号。只在这一层的词交给 `on_top_level`。
    fn close_parenthesis(&mut self, mut on_top_level: impl FnMut(&Token)) -> Option<Token> {
        let mut depth = 1;
        for token in self {
            match token.kind {
                TokenKind::Symbol(b'(') => depth += 1,
                TokenKind::Symbol(b')') => depth -= 1,
                // 语句都结束了，括号还没配上。
                TokenKind::Symbol(b';') => return None,
                _ if depth == 1 => on_top_level(&token),
                _ => {}
            }
            if depth == 0 {
                return Some(token);
            }
        }
        None
    }

    /// `asm("…" : 输出 : 输入 : 破坏)` 里第一个冒号到右括号之前。
    /// 里面常有拼出操作数的宏，语法只认标准写法。
    fn asm_operands(&self) -> Option<Range<usize>> {
        let mut tokens = self.clone();
        let is_qualifier = |token: &Token| token.kind == TokenKind::Word;
        let open = tokens.find(|token| !is_qualifier(token))?;
        if open.kind != TokenKind::Symbol(b'(') {
            return None;
        }
        let mut colon = None;
        let close = tokens.close_parenthesis(|token| {
            if token.kind == TokenKind::Symbol(b':') {
                colon.get_or_insert(token.range.start);
            }
        })?;
        Some(colon?..close.range.start)
    }

    /// `struct API Name {` 里的 `API`。`struct TAG name;` 里的是类型名，要留着。
    fn type_export_macro(&self) -> Option<Range<usize>> {
        let mut tokens = self.clone();
        let export = tokens.next()?;
        let is_macro = tokens.word(&export).is_some_and(is_macro_name);
        let name = tokens.next()?;
        if !is_macro || name.kind != TokenKind::Word {
            return None;
        }
        let after = tokens.next()?;
        let is_definition = match after.kind {
            TokenKind::Symbol(b'{' | b'<') => true,
            TokenKind::Symbol(b':') => tokens.next()?.kind != TokenKind::Symbol(b':'),
            _ => tokens.word(&after) == Some("final"),
        };
        is_definition.then_some(export.range)
    }

    /// 行首的 `API int32_t run(` 里的 `API`。后面要有类型和函数名，否则它自己就是类型。
    fn function_export_macro(&self, first: &Token) -> Option<Range<usize>> {
        let mut tokens = self.clone();
        let mut export = first.clone();
        loop {
            match tokens.word(&export)? {
                "template" => tokens.skip_angle_brackets()?,
                "static" | "inline" | "extern" | "constexpr" | "virtual" | "friend" => {}
                word if is_macro_name(word) => break,
                _ => return None,
            }
            export = tokens.next()?;
        }

        let mut names = 0;
        let mut angle_depth = 0;
        let mut follows_scope = false;
        for token in tokens.clone() {
            if token.starts_line {
                return None;
            }
            match token.kind {
                TokenKind::Word => {
                    let is_type =
                        |word: &str| !word.starts_with(|ch: char| ch.is_ascii_uppercase());
                    if names == 0 && !tokens.word(&token).is_some_and(is_type) {
                        return None;
                    }
                    names += usize::from(angle_depth == 0 && !follows_scope);
                }
                TokenKind::Symbol(b'(') => return (names >= 2).then_some(export.range),
                TokenKind::Symbol(_) if names == 0 => return None,
                TokenKind::Symbol(b'<') => angle_depth += 1,
                TokenKind::Symbol(b'>') => angle_depth -= 1,
                TokenKind::Symbol(b'*' | b'&' | b':' | b',') => {}
                _ => return None,
            }
            follows_scope = token.kind == TokenKind::Symbol(b':');
        }
        None
    }

    fn skip_angle_brackets(&mut self) -> Option<()> {
        let mut depth = 0;
        for token in self {
            match token.kind {
                TokenKind::Symbol(b'<') => depth += 1,
                TokenKind::Symbol(b'>') => depth -= 1,
                TokenKind::Symbol(b';' | b'{') => return None,
                _ => {}
            }
            if depth == 0 {
                return Some(());
            }
        }
        None
    }
}

impl Iterator for Tokens<'_> {
    type Item = Token;

    fn next(&mut self) -> Option<Token> {
        let bytes = self.text.as_bytes();
        let before = self.at;
        let blank = |byte: &&u8| byte.is_ascii_whitespace();
        let start = before + bytes[before..].iter().take_while(blank).count();
        let starts_line = start == 0 || bytes[before..start].contains(&b'\n');
        let rest = &bytes[start..];
        let find = |mark: &[u8], from: usize| {
            let found = memchr::memmem::find(rest.get(from..)?, mark)?;
            Some(from + found)
        };

        let (kind, len) = match *rest.first()? {
            b'/' if rest.starts_with(b"//") => {
                (TokenKind::Comment, find(b"\n", 0).unwrap_or(rest.len()))
            }
            b'/' if rest.starts_with(b"/*") => {
                let end = find(b"*/", 2).map_or(rest.len(), |end| end + 2);
                (TokenKind::Comment, end)
            }
            quote @ (b'"' | b'\'') => (TokenKind::String, quoted_len(rest, quote)),
            b'R' if rest.starts_with(b"R\"") => {
                // `R"名字( … )名字"`，中间什么都可以有。
                let open = find(b"(", 2).unwrap_or(rest.len());
                let close = [b")", &rest[2.min(open)..open], b"\""].concat();
                let end = find(&close, open).map_or(rest.len(), |end| end + close.len());
                (TokenKind::String, end)
            }
            byte if is_word(byte) => {
                let is_number = byte.is_ascii_digit();
                let continues = |byte: &&u8| is_word(**byte) || (is_number && **byte == b'\'');
                (TokenKind::Word, rest.iter().take_while(continues).count())
            }
            byte => (TokenKind::Symbol(byte), 1),
        };
        self.at = start + len;
        Some(Token {
            kind,
            range: start..self.at,
            starts_line,
        })
    }
}

/// 中文之类也算在词里，这样不会从一个字的中间切开。
fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || !byte.is_ascii()
}

/// 引号里的内容有多长，连同两边的引号。没写完的到行尾为止。
fn quoted_len(text: &[u8], quote: u8) -> usize {
    let mut at = 1;
    while let Some(&byte) = text.get(at) {
        match byte {
            b'\\' => at += 1,
            b'\n' => return at,
            _ if byte == quote => return at + 1,
            _ => {}
        }
        at += 1;
    }
    text.len()
}

#[cfg(test)]
#[path = "../../../../tests/unit/kernel/editor/syntax/c_skip.rs"]
mod tests;
