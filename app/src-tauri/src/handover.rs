//! What an agent is told of the part of a conversation it was not in. Put together from what Slave
//! kept, so changing agents costs no extra call.

use crate::types::{Action, Item, ItemKind, Review, Tool, ToolStatus};

/// About 10k tokens.
const MAX: usize = 40_000;
const MAX_ENTRY: usize = 6_000;
/// The end of a failed command's output: what the next agent needs to go on with it.
const MAX_FAILURE: usize = 1_500;

const INTRO: &str = "You are joining a conversation that is already under way. Below is the record \
of the part you have not seen; other assistants may have written it. Edits marked done are already \
in the files: read the files rather than trust the record for what they hold. What the user did \
not allow stays not allowed. The user's new message comes after the record.";

fn keep_start(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((end, _)) => format!("{} … (cut)", &text[..end]),
        None => text.into(),
    }
}

fn keep_end(text: &str, max: usize) -> &str {
    let skip = text.chars().count().saturating_sub(max);
    text.char_indices().nth(skip).map_or("", |(start, _)| &text[start..])
}

fn tool_entry(tool: &Tool) -> Option<String> {
    let what = match tool.action {
        // reading changed nothing, and the next agent reads for itself
        Action::Read => return None,
        Action::Edit => "Edit",
        Action::Run => "Command",
        Action::Send => "Sent",
        Action::Other => "Tool",
    };
    let outcome = match tool.status {
        ToolStatus::Done => "done",
        ToolStatus::Denied => "the user did not allow it",
        ToolStatus::Failed | ToolStatus::Running | ToolStatus::Waiting => "failed",
    };
    let mut entry = format!("[{what}: {} ({outcome})]", keep_start(&tool.target, MAX_ENTRY));
    if let (ToolStatus::Failed, Some(output)) = (tool.status, &tool.output) {
        entry = format!("{entry}\n{}", keep_end(output, MAX_FAILURE));
    }
    Some(entry)
}

fn note(note: &str) -> String {
    if note.is_empty() { String::new() } else { format!(" ({note})") }
}

fn entry(item: &Item) -> Option<String> {
    let text = keep_start(item.text.trim(), MAX_ENTRY);
    match item.kind {
        ItemKind::User => {
            let mut said = format!("User: {text}");
            if !item.pictures.is_empty() {
                let n = item.pictures.len();
                said += &format!(
                    "\n[with {n} pictures; you get the latest ones, if you can see pictures]"
                );
            }
            for file in &item.files {
                said += &format!("\n[with the file F{} {}]", file.id, file.name);
            }
            Some(said)
        }
        ItemKind::Text => Some(format!("Assistant: {text}")),
        ItemKind::Note => Some(format!("({text})")),
        ItemKind::Member => item.member.as_ref().map(|m| {
            let task = keep_start(&m.task, MAX_ENTRY);
            let change = m.change.as_ref().map_or("", |c| match c.review {
                Review::Taken => "\n[The user took its changes: they are in the files]",
                Review::Left => "\n[The user left its changes out: they are not in the files]",
                Review::Waiting => "\n[Its changes are not in the files: the user has not decided]",
            });
            let who = format!("{}{}", m.agent, note(&m.note));
            format!("[Helper {who} was asked: {task}]\nIts answer: {text}{change}")
        }),
        ItemKind::Tool => item.tool.as_ref().and_then(tool_entry),
        ItemKind::Error => None,
    }
}

/// For one who is asked something about it: the whole of a conversation, or its latest part.
pub fn record(items: &[Item]) -> String {
    let (mut room, mut kept) = (MAX, vec![]);
    for entry in items.iter().rev().filter_map(entry) {
        if entry.len() > room {
            kept.push("[what came before is left out]".to_owned());
            break;
        }
        room -= entry.len();
        kept.push(entry);
    }
    kept.reverse();
    kept.join("\n\n")
}

/// The user's message, after the record of what the agent missed, if it missed anything.
pub fn message(missed: &[Item], text: &str) -> String {
    let entries: Vec<String> = missed.iter().filter_map(entry).collect();
    if !missed.iter().any(|item| matches!(item.kind, ItemKind::User | ItemKind::Text)) {
        return text.into();
    }
    // the first entry says what it is all about; after it, the latest ones that fit
    let (first, rest) = entries.split_first().expect("a message was just found");
    let mut room = MAX.saturating_sub(first.len());
    let fitting = rest
        .iter()
        .rev()
        .take_while(|entry| {
            let fits = entry.len() <= room;
            room = room.saturating_sub(entry.len());
            fits
        })
        .count();
    let left_out = rest.len() - fitting;
    let mut record = vec![first.clone()];
    if left_out > 0 {
        record.push(format!("… {left_out} entries left out …"));
    }
    record.extend_from_slice(&rest[left_out..]);
    let record = record.join("\n\n");
    format!("{INTRO}\n\n<record>\n{record}\n</record>\n\nThe user's new message:\n\n{text}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn say(kind: ItemKind, text: &str) -> Item {
        Item::text("i", kind, text)
    }

    #[test]
    fn with_nothing_missed_the_message_goes_as_written() {
        assert_eq!(message(&[], "go on"), "go on");
        assert_eq!(message(&[say(ItemKind::Note, "Codex takes over")], "go on"), "go on");
    }

    #[test]
    fn a_long_record_keeps_the_goal_and_the_latest() {
        let mut items = vec![say(ItemKind::User, "THE GOAL")];
        items.extend((0..100).map(|n| say(ItemKind::Text, &format!("{n}={}", "字".repeat(1000)))));

        let text = message(&items, "go on");

        assert!(text.contains("THE GOAL") && text.contains("99=") && !text.contains("50="));
        assert!(text.contains("entries left out"));
        assert!(text.len() < MAX + 2_000, "{}", text.len());
    }

    #[test]
    fn a_refusal_is_passed_on() {
        let tool = Tool {
            action: Action::Run,
            target: "git push".into(),
            diff: None,
            output: None,
            status: ToolStatus::Denied,
            approval: None,
        };
        let items = [say(ItemKind::User, "ship it"), Item::tool("t", tool)];

        assert!(message(&items, "x").contains("[Command: git push (the user did not allow it)]"));
    }
}
