// SPDX-License-Identifier: GPL-3.0-or-later
//! Launch options as Steam has them: one line in which `%command%` stands
//! for the game.

/// Stands for the game, in small or capital letters.
fn is_command(word: &str) -> bool {
    word == "%command%" || word == "%COMMAND%"
}

/// What the user added to the start of a game.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Options {
    /// Environment variables.
    pub env: Vec<(String, String)>,
    /// A program, with its arguments, that is to start the game.
    pub wrapper: Vec<String>,
    /// Further arguments for the game.
    pub args: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the launch options have a quotation mark without its counterpart")]
pub struct Unclosed;

impl Options {
    /// Reads such a line. Before `%command%`, `NAME=value` is an environment
    /// variable, and anything else the program to start the game with; what
    /// comes after are arguments for the game. Without `%command%`, all of
    /// it is. Quotation marks and `\` work as in a shell, but nothing is
    /// expanded.
    pub fn parse(line: &str) -> Result<Options, Unclosed> {
        let mut args = words(line)?;
        let mut options = Options::default();
        if let Some(at) = args.iter().position(|word| is_command(word)) {
            let rest = args.split_off(at + 1);
            args.pop();
            for word in std::mem::replace(&mut args, rest) {
                match variable(&word) {
                    Some(variable) => options.env.push(variable),
                    None => options.wrapper.push(word),
                }
            }
        }
        options.args = args;
        Ok(options)
    }
}

/// Whether `line` sets environment variables but lacks the `%command%` that
/// would make them such.
pub fn lacks_command(line: &str) -> bool {
    words(line).is_ok_and(|words| {
        !words.iter().any(|word| is_command(word))
            && words.first().is_some_and(|word| variable(word).is_some())
    })
}

/// `word` as a variable and its value.
fn variable(word: &str) -> Option<(String, String)> {
    let (name, value) = word.split_once('=')?;
    let is_name = !name.starts_with(|c: char| c.is_ascii_digit())
        && !name.is_empty()
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    is_name.then(|| (name.to_owned(), value.to_owned()))
}

/// Splits `line` like a shell.
fn words(line: &str) -> Result<Vec<String>, Unclosed> {
    let mut words = Vec::new();
    // `Some` once a word has begun, which `""` does too.
    let mut word: Option<String> = None;
    let mut quote = None;
    // A zero byte cannot be passed to a program.
    let mut chars = line.chars().filter(|c| *c != '\0').peekable();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(mark), c) if c == mark => quote = None,
            (Some('"'), '\\') if matches!(chars.peek(), Some('"' | '\\')) => {
                word.get_or_insert_default().extend(chars.next());
            }
            (Some(_), c) => word.get_or_insert_default().push(c),
            (None, '"' | '\'') => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            (None, '\\') => word.get_or_insert_default().extend(chars.next()),
            (None, c) if c.is_whitespace() => words.extend(word.take()),
            (None, c) => word.get_or_insert_default().push(c),
        }
    }
    if quote.is_some() {
        return Err(Unclosed);
    }
    words.extend(word);
    Ok(words)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(line: &str) -> (Vec<String>, String, String) {
        let options = Options::parse(line).unwrap();
        let env = options.env.iter().map(|(name, value)| format!("{name}={value}"));
        (env.collect(), options.wrapper.join("|"), options.args.join("|"))
    }

    fn expected(env: &[&str], wrapper: &str, args: &str) -> (Vec<String>, String, String) {
        let env = env.iter().map(|variable| (*variable).to_owned());
        (env.collect(), wrapper.to_owned(), args.to_owned())
    }

    #[test]
    fn the_command_divides_the_line() {
        assert_eq!(
            parsed("PROTON_ENABLE_WAYLAND=1 mangohud %command% -windowed --fps 60"),
            expected(&["PROTON_ENABLE_WAYLAND=1"], "mangohud", "-windowed|--fps|60")
        );
        assert_eq!(parsed("A=1 mangohud %COMMAND% -x"), expected(&["A=1"], "mangohud", "-x"));
        // In any order.
        assert_eq!(
            parsed("gamescope -W 1920 -- mangohud A=1 B= %command%"),
            expected(&["A=1", "B="], "gamescope|-W|1920|--|mangohud", "")
        );
        assert_eq!(parsed("%command% KEY=1"), expected(&[], "", "KEY=1"));
        assert_eq!(parsed("-windowed -x=1"), expected(&[], "", "-windowed|-x=1"));
        assert_eq!(parsed("  "), expected(&[], "", ""));
        assert_eq!(parsed("--a=b 1C=2 %command%"), expected(&[], "--a=b|1C=2", ""));
    }

    #[test]
    fn quotes_keep_words_together() {
        assert_eq!(
            parsed(r#"A="two words" B='x "y"' my\ tool %command% "" "a\"b\c""#),
            expected(&["A=two words", "B=x \"y\""], "my tool", "|a\"b\\c")
        );
        assert_eq!(Options::parse("mangohud \"%command%"), Err(Unclosed));
    }

    #[test]
    fn a_forgotten_command_is_noticed() {
        assert!(lacks_command("PROTON_ENABLE_WAYLAND=1"));
        for fine in ["", "-windowed", "A=1 %command%", "A=1 %COMMAND%", "-x A=1", "\"A=1"] {
            assert!(!lacks_command(fine), "{fine}");
        }
    }
}
