use tdlib::enums::TextEntityType;
use tdlib::types::FormattedText;

use crate::utils::{escape, linkify};

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct RichText {
    pub(crate) blocks: Vec<Block>,
    /// The original unformatted text, used for copying and empty checks.
    pub(crate) plain_text: String,
}

/// A byte range in a plain-text string that should be covered until revealed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SpoilerSpan {
    pub(crate) start: usize,
    pub(crate) end: usize,
}

/// Text used in non-interactive previews, along with the byte ranges of any
/// spoilers in it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct PreviewText {
    pub(crate) text: String,
    pub(crate) spoiler_spans: Vec<SpoilerSpan>,
}

impl PreviewText {
    pub(crate) fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            spoiler_spans: Vec::new(),
        }
    }

    pub(crate) fn from_formatted_text(formatted_text: &FormattedText) -> Self {
        Self {
            text: formatted_text.text.clone(),
            spoiler_spans: spoiler_spans(formatted_text),
        }
    }

    pub(crate) fn redacted(&self) -> String {
        redact_spans(&self.text, &self.spoiler_spans)
    }
}

impl From<String> for PreviewText {
    fn from(text: String) -> Self {
        Self::plain(text)
    }
}

impl From<&str> for PreviewText {
    fn from(text: &str) -> Self {
        Self::plain(text)
    }
}

/// Returns the byte ranges of all spoiler entities in the formatted text.
pub(crate) fn spoiler_spans(formatted_text: &FormattedText) -> Vec<SpoilerSpan> {
    let text = &formatted_text.text;
    let mut spans = Vec::new();

    for entity in &formatted_text.entities {
        if !matches!(entity.r#type, TextEntityType::Spoiler) {
            continue;
        }
        if entity.offset < 0 || entity.length <= 0 {
            continue;
        }

        let utf16_start = entity.offset as usize;
        let utf16_end = utf16_start.saturating_add(entity.length as usize);
        let start = utf16_to_byte(text, utf16_start);
        let end = utf16_to_byte(text, utf16_end).min(text.len());

        if start < end && start < text.len() {
            spans.push(SpoilerSpan { start, end });
        }
    }

    spans.sort_by(|a, b| a.start.cmp(&b.start).then_with(|| b.end.cmp(&a.end)));
    spans
}

/// Replaces spoiler characters in a plain-text string with a shaded block
/// character as a text-only fallback.
pub(crate) fn redact_spans(text: &str, spans: &[SpoilerSpan]) -> String {
    if spans.is_empty() {
        return text.to_string();
    }

    let mut masked = vec![false; text.len()];
    for span in spans {
        let start = span.start.min(text.len());
        let end = span.end.min(text.len());
        for byte in &mut masked[start..end] {
            *byte = true;
        }
    }

    let mut result = String::with_capacity(text.len());
    for (byte, c) in text.char_indices() {
        if masked[byte] && c != '\n' {
            result.push('░');
        } else {
            result.push(c);
        }
    }
    result
}

fn utf16_to_byte(text: &str, target: usize) -> usize {
    let mut utf16 = 0usize;
    let mut byte = 0usize;

    for c in text.chars() {
        if utf16 >= target {
            return byte;
        }
        utf16 += c.len_utf16();
        byte += c.len_utf8();
        if utf16 >= target {
            return byte;
        }
    }

    text.len()
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Block {
    Paragraph(Vec<Inline>),
    Quote {
        expandable: bool,
        content: Vec<Block>,
    },
    Code {
        language: Option<String>,
        text: String,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Inline {
    Text(String),
    Formatted {
        style: TextStyle,
        children: Vec<Inline>,
    },
    Link {
        action: LinkAction,
        children: Vec<Inline>,
    },
    Code(String),
    Spoiler(Vec<Inline>),
    CustomEmoji {
        id: i64,
        fallback: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TextStyle {
    Bold,
    Italic,
    Underline,
    Strikethrough,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LinkAction {
    Url(String),
    EmailAddress(String),
    PhoneNumber(String),
    TextUrl(String),
    Mention(String),
    Hashtag(String),
    Cashtag(String),
    BotCommand(String),
    BankCardNumber(String),
    MentionName(i64),
    MediaTimestamp(i32),
}

impl RichText {
    pub(crate) fn from_plain_text(text: impl Into<String>) -> Self {
        let text = text.into();
        if text.is_empty() {
            Self::default()
        } else {
            Self {
                blocks: vec![Block::Paragraph(vec![Inline::Text(text.clone())])],
                plain_text: text,
            }
        }
    }

    pub(crate) fn from_italic_text(text: impl Into<String>) -> Self {
        let text = text.into();
        let blocks = if text.is_empty() {
            Vec::new()
        } else {
            vec![Block::Paragraph(vec![Inline::Formatted {
                style: TextStyle::Italic,
                children: vec![Inline::Text(text.clone())],
            }])]
        };
        Self {
            blocks,
            plain_text: text,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.plain_text.is_empty()
    }

    pub(crate) fn to_markup(&self) -> String {
        let mut output = String::new();
        write_blocks_markup(&self.blocks, &mut output);
        output
    }
}

#[derive(Clone, Debug)]
struct ConvertedEntity {
    start: usize,
    end: usize,
    kind: ConvertedKind,
}

#[derive(Clone, Debug)]
enum ConvertedKind {
    Inline(InlineKind),
    Quote { expandable: bool },
    CodeBlock { language: Option<String> },
}

#[derive(Clone, Debug)]
enum InlineKind {
    TextStyle(TextStyle),
    Link(LinkAction),
    Spoiler,
    Code,
    CustomEmoji(i64),
}

impl ConvertedEntity {
    fn to_inline(&self, chars: &[char], children: Vec<Inline>) -> Inline {
        match &self.kind {
            ConvertedKind::Inline(InlineKind::TextStyle(style)) => Inline::Formatted {
                style: *style,
                children,
            },
            ConvertedKind::Inline(InlineKind::Link(action)) => Inline::Link {
                action: action.clone(),
                children,
            },
            ConvertedKind::Inline(InlineKind::Spoiler) => Inline::Spoiler(children),
            ConvertedKind::Inline(InlineKind::Code) => {
                Inline::Code(chars[self.start..self.end].iter().collect())
            }
            ConvertedKind::Inline(InlineKind::CustomEmoji(id)) => Inline::CustomEmoji {
                id: *id,
                fallback: chars[self.start..self.end].iter().collect(),
            },
            ConvertedKind::Quote { .. } | ConvertedKind::CodeBlock { .. } => {
                unreachable!("block entity used as inline entity")
            }
        }
    }
}

/// Parses a TDLib formatted text into a structured rich-text model.
///
/// TDLib stores entity offsets and lengths as UTF-16 code units while Rust
/// strings are UTF-8, so the parser first builds a UTF-16 offset table and
/// converts entity ranges to character indices.
pub(crate) fn parse(formatted_text: &FormattedText) -> RichText {
    let mut chars = Vec::with_capacity(formatted_text.text.chars().count());
    let mut utf16_offsets = Vec::with_capacity(chars.len() + 1);
    let mut utf16_offset = 0usize;

    for c in formatted_text.text.chars() {
        utf16_offsets.push(utf16_offset);
        chars.push(c);
        utf16_offset += c.len_utf16();
    }
    utf16_offsets.push(utf16_offset);

    let mut inline_entities = Vec::new();
    let mut block_entities = Vec::new();

    for entity in &formatted_text.entities {
        if entity.offset < 0 || entity.length <= 0 {
            continue;
        }

        let utf16_start = entity.offset as usize;
        let utf16_end = utf16_start.saturating_add(entity.length as usize);
        let start = char_index_for_utf16(&utf16_offsets, utf16_start);
        let end = char_index_for_utf16(&utf16_offsets, utf16_end);

        if start >= end || start >= chars.len() {
            continue;
        }

        let end = end.min(chars.len());
        let kind = convert_entity(&entity.r#type, &chars[start..end]);

        let converted = ConvertedEntity { start, end, kind };
        match converted.kind {
            ConvertedKind::Inline(_) => inline_entities.push(converted),
            ConvertedKind::Quote { .. } | ConvertedKind::CodeBlock { .. } => {
                block_entities.push(converted);
            }
        }
    }

    sort_entities(&mut inline_entities);
    sort_entities(&mut block_entities);

    let blocks = build_blocks(&chars, 0, chars.len(), &inline_entities, &block_entities);

    RichText {
        blocks,
        plain_text: formatted_text.text.clone(),
    }
}

fn build_blocks(
    chars: &[char],
    range_start: usize,
    range_end: usize,
    inline_entities: &[ConvertedEntity],
    block_entities: &[ConvertedEntity],
) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut cursor = range_start;
    let mut after_block = false;

    for (index, block_entity) in block_entities.iter().enumerate() {
        if block_entity.start < range_start || block_entity.end > range_end {
            continue;
        }

        if block_entity.start < cursor {
            // Overlapping block entities are not valid TDLib input; skip the
            // inner one instead of producing broken markup.
            continue;
        }

        push_paragraph(
            &mut blocks,
            chars,
            cursor,
            block_entity.start,
            after_block,
            true,
            inline_entities,
        );

        match &block_entity.kind {
            ConvertedKind::Quote { expandable } => {
                let mut content_start = block_entity.start;
                let mut content_end = block_entity.end;

                // Telegram clients may include the newlines that separate the
                // quote from the surrounding text in the entity range.
                if content_start < content_end && chars[content_start] == '\n' {
                    content_start += 1;
                }
                if content_start < content_end && chars[content_end - 1] == '\n' {
                    content_end -= 1;
                }

                if content_start < content_end {
                    let nested_entities = block_entities
                        .iter()
                        .skip(index + 1)
                        .filter(|entity| {
                            entity.start >= content_start
                                && entity.end <= content_end
                                && entity.start >= block_entity.start
                                && entity.end <= block_entity.end
                                && !(entity.start == block_entity.start
                                    && entity.end == block_entity.end)
                        })
                        .cloned()
                        .collect::<Vec<_>>();

                    let content = build_blocks(
                        chars,
                        content_start,
                        content_end,
                        inline_entities,
                        &nested_entities,
                    );

                    if !content.is_empty() {
                        blocks.push(Block::Quote {
                            expandable: *expandable,
                            content,
                        });
                    }
                }
            }
            ConvertedKind::CodeBlock { language } => {
                if block_entity.start < block_entity.end {
                    let text: String = chars[block_entity.start..block_entity.end].iter().collect();
                    let text = text.strip_suffix('\n').map(str::to_string).unwrap_or(text);
                    if !text.is_empty() {
                        blocks.push(Block::Code {
                            language: language.clone(),
                            text,
                        });
                    }
                }
            }
            ConvertedKind::Inline(_) => unreachable!("inline entity in block list"),
        }

        cursor = block_entity.end;
        after_block = true;
    }

    push_paragraph(
        &mut blocks,
        chars,
        cursor,
        range_end,
        after_block,
        false,
        inline_entities,
    );

    blocks
}

fn sort_entities(entities: &mut [ConvertedEntity]) {
    entities.sort_by(|a, b| a.start.cmp(&b.start).then_with(|| b.end.cmp(&a.end)));
}

fn char_index_for_utf16(offsets: &[usize], target: usize) -> usize {
    match offsets.binary_search(&target) {
        Ok(index) => index,
        Err(index) => index.min(offsets.len().saturating_sub(1)),
    }
}

fn convert_entity(entity: &TextEntityType, text: &[char]) -> ConvertedKind {
    use tdlib::enums::TextEntityType::*;

    let text_string = || text.iter().collect::<String>();

    match entity {
        Bold => ConvertedKind::Inline(InlineKind::TextStyle(TextStyle::Bold)),
        Italic => ConvertedKind::Inline(InlineKind::TextStyle(TextStyle::Italic)),
        Underline => ConvertedKind::Inline(InlineKind::TextStyle(TextStyle::Underline)),
        Strikethrough => ConvertedKind::Inline(InlineKind::TextStyle(TextStyle::Strikethrough)),
        Spoiler => ConvertedKind::Inline(InlineKind::Spoiler),
        Code => ConvertedKind::Inline(InlineKind::Code),
        Pre => ConvertedKind::CodeBlock { language: None },
        PreCode(data) => ConvertedKind::CodeBlock {
            language: if data.language.is_empty() {
                None
            } else {
                Some(data.language.clone())
            },
        },
        BlockQuote => ConvertedKind::Quote { expandable: false },
        ExpandableBlockQuote => ConvertedKind::Quote { expandable: true },
        Url => ConvertedKind::Inline(InlineKind::Link(LinkAction::Url(text_string()))),
        EmailAddress => {
            ConvertedKind::Inline(InlineKind::Link(LinkAction::EmailAddress(text_string())))
        }
        PhoneNumber => {
            ConvertedKind::Inline(InlineKind::Link(LinkAction::PhoneNumber(text_string())))
        }
        TextUrl(data) => {
            ConvertedKind::Inline(InlineKind::Link(LinkAction::TextUrl(data.url.clone())))
        }
        Mention => ConvertedKind::Inline(InlineKind::Link(LinkAction::Mention(text_string()))),
        Hashtag => ConvertedKind::Inline(InlineKind::Link(LinkAction::Hashtag(text_string()))),
        Cashtag => ConvertedKind::Inline(InlineKind::Link(LinkAction::Cashtag(text_string()))),
        BotCommand => {
            ConvertedKind::Inline(InlineKind::Link(LinkAction::BotCommand(text_string())))
        }
        BankCardNumber => {
            ConvertedKind::Inline(InlineKind::Link(LinkAction::BankCardNumber(text_string())))
        }
        MentionName(data) => {
            ConvertedKind::Inline(InlineKind::Link(LinkAction::MentionName(data.user_id)))
        }
        CustomEmoji(data) => ConvertedKind::Inline(InlineKind::CustomEmoji(data.custom_emoji_id)),
        MediaTimestamp(data) => ConvertedKind::Inline(InlineKind::Link(
            LinkAction::MediaTimestamp(data.media_timestamp),
        )),
    }
}

fn push_paragraph(
    blocks: &mut Vec<Block>,
    chars: &[char],
    mut start: usize,
    mut end: usize,
    after_block: bool,
    before_block: bool,
    inline_entities: &[ConvertedEntity],
) {
    if after_block && start < end && chars[start] == '\n' {
        start += 1;
    }

    if before_block && start < end && chars[end - 1] == '\n' {
        // Preserve a single remaining newline between two blocks: it represents
        // an intentional blank line rather than the line break separating the
        // paragraph from the following block.
        if !(after_block && end - start == 1 && chars[start] == '\n') {
            end -= 1;
        }
    }

    if start >= end {
        return;
    }

    let clipped = clip_inline_entities(inline_entities, start, end);
    blocks.push(Block::Paragraph(build_inline(chars, start, end, &clipped)));
}

fn clip_inline_entities(
    entities: &[ConvertedEntity],
    range_start: usize,
    range_end: usize,
) -> Vec<ConvertedEntity> {
    let mut clipped = Vec::new();

    for entity in entities {
        let start = entity.start.max(range_start);
        let end = entity.end.min(range_end);
        if start < end {
            clipped.push(ConvertedEntity {
                start,
                end,
                kind: entity.kind.clone(),
            });
        }
    }

    sort_entities(&mut clipped);
    clipped
}

fn build_inline(
    chars: &[char],
    range_start: usize,
    range_end: usize,
    entities: &[ConvertedEntity],
) -> Vec<Inline> {
    let mut result = Vec::new();
    let mut cursor = range_start;
    let mut index = 0usize;

    while index < entities.len() {
        let entity = &entities[index];

        if entity.start < cursor || entity.end > range_end || entity.start >= entity.end {
            index += 1;
            continue;
        }

        if entity.start > cursor {
            result.push(Inline::Text(chars[cursor..entity.start].iter().collect()));
        }

        let mut nested_end = index + 1;
        while nested_end < entities.len() {
            let nested = &entities[nested_end];
            if nested.start >= entity.end {
                break;
            }
            if nested.start >= entity.start && nested.end <= entity.end {
                nested_end += 1;
            } else {
                break;
            }
        }

        let children = build_inline(
            chars,
            entity.start,
            entity.end,
            &entities[index + 1..nested_end],
        );

        result.push(entity.to_inline(chars, children));
        cursor = entity.end;
        index = nested_end;
    }

    if cursor < range_end {
        result.push(Inline::Text(chars[cursor..range_end].iter().collect()));
    }

    result
}

pub(crate) fn inline_to_markup_with_spoilers(inlines: &[Inline]) -> (String, Vec<SpoilerSpan>) {
    let mut writer = MarkupWriter::default();
    writer.write_inline_markup(inlines);
    (writer.output, writer.spoiler_spans)
}

#[derive(Default)]
struct MarkupWriter {
    output: String,
    plain_len: usize,
    spoiler_spans: Vec<SpoilerSpan>,
}

impl MarkupWriter {
    fn push_text(&mut self, text: &str) {
        self.output.push_str(&escape(text));
        self.plain_len += text.len();
    }

    fn write_blocks_markup(&mut self, blocks: &[Block]) {
        for (index, block) in blocks.iter().enumerate() {
            if index > 0 {
                self.output.push('\n');
                self.plain_len += 1;
            }

            match block {
                Block::Paragraph(inlines) => self.write_inline_markup(inlines),
                Block::Quote { content, .. } => self.write_blocks_markup(content),
                Block::Code { text, .. } => {
                    self.output.push_str("<tt>");
                    self.push_text(text);
                    self.output.push_str("</tt>");
                }
            }
        }
    }

    fn write_inline_markup(&mut self, inlines: &[Inline]) {
        for inline in inlines {
            match inline {
                Inline::Text(text) => self.push_text(text),
                Inline::Formatted { style, children } => {
                    let tag = match style {
                        TextStyle::Bold => "b",
                        TextStyle::Italic => "i",
                        TextStyle::Underline => "u",
                        TextStyle::Strikethrough => "s",
                    };
                    self.output.push('<');
                    self.output.push_str(tag);
                    self.output.push('>');
                    self.write_inline_markup(children);
                    self.output.push_str("</");
                    self.output.push_str(tag);
                    self.output.push('>');
                }
                Inline::Link { action, children } => {
                    if let Some(href) = link_href(action) {
                        self.output.push_str("<a href='");
                        self.output.push_str(&escape(&href));
                        self.output.push_str("'>");
                        self.write_inline_markup(children);
                        self.output.push_str("</a>");
                    } else {
                        self.write_inline_markup(children);
                    }
                }
                Inline::Code(text) => {
                    self.output.push_str("<tt>");
                    self.push_text(text);
                    self.output.push_str("</tt>");
                }
                Inline::Spoiler(children) => {
                    let start = self.plain_len;
                    self.write_inline_markup(children);
                    let end = self.plain_len;
                    if start < end {
                        self.spoiler_spans.push(SpoilerSpan { start, end });
                    }
                }
                Inline::CustomEmoji { fallback, .. } => self.push_text(fallback),
            }
        }
    }
}

fn write_blocks_markup(blocks: &[Block], output: &mut String) {
    let mut writer = MarkupWriter::default();
    writer.write_blocks_markup(blocks);
    output.push_str(&writer.output);
}

fn link_href(action: &LinkAction) -> Option<String> {
    match action {
        LinkAction::Url(url) => Some(linkify(url)),
        LinkAction::EmailAddress(email) => Some(format!("mailto:{email}")),
        LinkAction::PhoneNumber(phone) => Some(format!("tel:{phone}")),
        LinkAction::TextUrl(url) => Some(url.clone()),
        LinkAction::Mention(_)
        | LinkAction::Hashtag(_)
        | LinkAction::Cashtag(_)
        | LinkAction::BotCommand(_)
        | LinkAction::BankCardNumber(_)
        | LinkAction::MentionName(_)
        | LinkAction::MediaTimestamp(_) => None,
    }
}
