//! Turns a script command template into an argv, with no shell involved.

use std::net::Ipv4Addr;

/// Substitutes every `{IP}` in `template`, then splits it into arguments.
///
/// Single and double quotes group words (and may be glued to adjacent text);
/// inside either kind the content is literal. A backslash is always literal so
/// Windows paths survive. An unterminated quote or an empty command is an error.
#[cfg_attr(not(test), expect(dead_code))]
pub fn render(template: &str, ip: Ipv4Addr) -> Result<Vec<String>, String> {
    let text = template.replace("{IP}", &ip.to_string());
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut in_arg = false;
    let mut quote: Option<char> = None;
    for c in text.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => cur.push(c),
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                in_arg = true;
            }
            None if c.is_whitespace() => {
                if in_arg {
                    args.push(std::mem::take(&mut cur));
                    in_arg = false;
                }
            }
            None => {
                cur.push(c);
                in_arg = true;
            }
        }
    }
    if let Some(q) = quote {
        return Err(format!("unterminated {q} quote in command"));
    }
    if in_arg {
        args.push(cur);
    }
    if args.is_empty() {
        return Err("empty command".to_string());
    }
    Ok(args)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(s: &str) -> Vec<String> {
        render(s, Ipv4Addr::new(192, 168, 1, 42)).unwrap()
    }

    #[test]
    fn substitutes_every_ip_and_splits_arguments() {
        assert_eq!(
            argv("npm run send -- {IP}"),
            ["npm", "run", "send", "--", "192.168.1.42"]
        );
        assert_eq!(
            argv("ping {IP} {IP}"),
            ["ping", "192.168.1.42", "192.168.1.42"]
        );
        assert_eq!(
            argv("node tools/kaihen.mjs {IP} --dir \"a b\""),
            ["node", "tools/kaihen.mjs", "192.168.1.42", "--dir", "a b"]
        );
    }

    #[test]
    fn empty_or_unterminated_commands_are_errors() {
        assert!(render("   ", Ipv4Addr::LOCALHOST).is_err());
        assert!(render("", Ipv4Addr::LOCALHOST).is_err());
        assert!(render("echo \"oops", Ipv4Addr::LOCALHOST).is_err());
        assert!(render("echo 'oops", Ipv4Addr::LOCALHOST).is_err());
    }

    #[test]
    fn quote_edge_cases() {
        assert_eq!(argv("echo 'a \"b\" c'"), ["echo", "a \"b\" c"]);
        assert_eq!(argv("echo \"it's\""), ["echo", "it's"]);
        assert_eq!(argv("echo pre\"a b\"post"), ["echo", "prea bpost"]);
        assert_eq!(argv("echo '' x"), ["echo", "", "x"]);
        assert_eq!(argv("run \"--ip={IP}\""), ["run", "--ip=192.168.1.42"]);
        assert_eq!(argv("run C:\\tools\\x.exe"), ["run", "C:\\tools\\x.exe"]);
        assert_eq!(argv("  a \t b\n"), ["a", "b"]);
    }
}
