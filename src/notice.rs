//! The original's `OptOutNotice`: the same words, colours and hover.
//!
//! lib.rs calls nothing here; `session::tick` shows the notice.

use mod_api::text::TextStyle;
use mod_api::{ClientHost, Text, TextHover};

pub fn show(host: &mut dyn ClientHost) {
    if let Err(error) = host.chat_line(message()) {
        eprintln!("[MarlowCrystal] could not show the opt-out notice: {error:?}");
    }
}

fn style(color: &str, hover: Option<&Text>) -> TextStyle {
    // TextStyle is non_exhaustive, so it cannot be written as a literal.
    let mut style = TextStyle::default();
    style.color = Some(color.into());
    style.hover = hover.map(|text| TextHover::Text(Box::new(text.clone())));
    style
}

fn colored(text: &str, color: &str) -> Text {
    Text::literal(text).with_style(style(color, None))
}

fn hover() -> Text {
    Text::literal("")
        .append(colored("Why is this disabled?\n", "aqua"))
        .append(colored(
            "• This server has requested Marlow's Crystal Optimizer to be disabled.\n",
            "gray",
        ))
        .append(colored(
            "• This may be to enforce server rules or avoid compatibility issues.\n",
            "gray",
        ))
        .append(colored(
            "\nThis only applies while you are connected to this server.",
            "dark_gray",
        ))
}

fn message() -> Text {
    let hover = hover();
    // The prefix's root carries the hover, so its children inherit it.
    Text::literal("[")
        .with_style(style("gray", Some(&hover)))
        .append(colored("Marlow's Crystal Optimizer", "aqua"))
        .append(colored("] ", "gray"))
        .append(Text::literal("Optimizer disabled on this server.").with_style(style("red", Some(&hover))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mod_api::text::TextContent;

    /// The text and colour of a part and of everything under it, in reading order.
    fn parts(text: &Text) -> Vec<(String, Option<String>)> {
        let TextContent::Literal(value) = &text.content else {
            panic!("not a literal");
        };
        let mut out = vec![(value.clone(), text.style.color.clone())];
        out.extend(text.children.iter().flat_map(parts));
        out
    }

    fn expect(list: &[(&str, Option<&str>)]) -> Vec<(String, Option<String>)> {
        list.iter()
            .map(|(text, color)| (text.to_string(), color.map(str::to_owned)))
            .collect()
    }

    #[test]
    fn words_and_colours() {
        assert_eq!(
            parts(&message()),
            expect(&[
                ("[", Some("gray")),
                ("Marlow's Crystal Optimizer", Some("aqua")),
                ("] ", Some("gray")),
                ("Optimizer disabled on this server.", Some("red")),
            ])
        );
        assert_eq!(
            parts(&hover()),
            expect(&[
                ("", None),
                ("Why is this disabled?\n", Some("aqua")),
                ("• This server has requested Marlow's Crystal Optimizer to be disabled.\n", Some("gray")),
                ("• This may be to enforce server rules or avoid compatibility issues.\n", Some("gray")),
                ("\nThis only applies while you are connected to this server.", Some("dark_gray")),
            ])
        );
    }

    #[test]
    fn hover_is_on_the_prefix_and_the_sentence() {
        let message = message();
        let expected = Some(TextHover::Text(Box::new(hover())));
        assert!(message.style.hover == expected);
        assert!(message.children[2].style.hover == expected);
    }
}
