use tdlib::enums::TextEntityType;
use tdlib::types::FormattedText;

use crate::utils::escape;
use crate::utils::linkify;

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

/// A byte range in the flattened text that corresponds to a block decoration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BlockSpan {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) kind: BlockKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BlockKind {
    Quote { depth: usize, expandable: bool },
    Code,
}

/// A byte range in the flattened text that belongs to a custom emoji.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct EmojiSpan {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) id: i64,
}

/// A rich text prepared for rendering by a single `GtkLabel`.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct FlattenedRichText {
    pub(crate) markup: String,
    pub(crate) plain: String,
    pub(crate) blocks: Vec<BlockSpan>,
    pub(crate) spoiler_spans: Vec<SpoilerSpan>,
    pub(crate) emoji_spans: Vec<EmojiSpan>,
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

/// Flattens rich text into a single markup string and the metadata needed to
/// decorate it inside one `GtkLabel`.
pub(crate) fn flatten(rich_text: &RichText) -> FlattenedRichText {
    let mut writer = MarkupWriter::default();
    writer.write_blocks_markup(&rich_text.blocks, 0);
    writer
        .blocks
        .sort_by(|a, b| a.start.cmp(&b.start).then_with(|| b.end.cmp(&a.end)));

    FlattenedRichText {
        markup: writer.output,
        plain: writer.plain,
        blocks: writer.blocks,
        spoiler_spans: writer.spoiler_spans,
        emoji_spans: writer.emoji_spans,
    }
}

#[derive(Default)]
struct MarkupWriter {
    output: String,
    plain: String,
    spoiler_spans: Vec<SpoilerSpan>,
    blocks: Vec<BlockSpan>,
    emoji_spans: Vec<EmojiSpan>,
}

impl MarkupWriter {
    fn push_text(&mut self, text: &str) {
        self.output.push_str(&escape(text));
        self.plain.push_str(text);
    }

    fn push_raw_text(&mut self, text: &str) {
        self.output.push_str(text);
        self.plain.push_str(text);
    }

    fn write_blocks_markup(&mut self, blocks: &[Block], quote_depth: usize) {
        for (index, block) in blocks.iter().enumerate() {
            if index > 0 {
                self.push_raw_text("\n");
            }

            match block {
                Block::Paragraph(inlines) => self.write_inline_markup(inlines),
                Block::Quote {
                    expandable,
                    content,
                } => {
                    let start = self.plain.len();
                    self.write_blocks_markup(content, quote_depth + 1);
                    let end = self.plain.len();
                    if start < end {
                        self.blocks.push(BlockSpan {
                            start,
                            end,
                            kind: BlockKind::Quote {
                                depth: quote_depth,
                                expandable: *expandable,
                            },
                        });
                    }
                }
                Block::Code { text, .. } => {
                    let start = self.plain.len();
                    self.output.push_str("<tt>");
                    self.push_text(text);
                    self.output.push_str("</tt>");
                    let end = self.plain.len();
                    if start < end {
                        self.blocks.push(BlockSpan {
                            start,
                            end,
                            kind: BlockKind::Code,
                        });
                    }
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
                    let start = self.plain.len();
                    self.write_inline_markup(children);
                    let end = self.plain.len();
                    if start < end {
                        self.spoiler_spans.push(SpoilerSpan { start, end });
                    }
                }
                Inline::CustomEmoji { id, fallback } => {
                    let start = self.plain.len();
                    self.push_text(fallback);
                    let end = self.plain.len();
                    if start < end {
                        self.emoji_spans.push(EmojiSpan {
                            start,
                            end,
                            id: *id,
                        });
                    }
                }
            }
        }
    }
}

fn write_blocks_markup(blocks: &[Block], output: &mut String) {
    let mut writer = MarkupWriter::default();
    writer.write_blocks_markup(blocks, 0);
    output.push_str(&writer.output);
}

const MENTION_URI_PREFIX: &str = "papl://mention/";
const USER_URI_PREFIX: &str = "papl://user/";
const HASHTAG_URI_PREFIX: &str = "papl://hashtag/";

/// A link target handled inside Paper Plane instead of by the system URI
/// handler.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum InternalLink {
    Mention(String),
    User(i64),
    Hashtag(String),
}

/// Parses an internal link generated by [`link_href`].
pub(crate) fn parse_internal_link(uri: &str) -> Option<InternalLink> {
    if let Some(value) = uri.strip_prefix(MENTION_URI_PREFIX) {
        let username = percent_decode(value)?;
        if username.is_empty() {
            return None;
        }
        return Some(InternalLink::Mention(username));
    }

    if let Some(value) = uri.strip_prefix(USER_URI_PREFIX) {
        return value.parse().ok().map(InternalLink::User);
    }

    if let Some(value) = uri.strip_prefix(HASHTAG_URI_PREFIX) {
        return percent_decode(value).map(InternalLink::Hashtag);
    }

    None
}

fn link_href(action: &LinkAction) -> Option<String> {
    match action {
        LinkAction::Url(url) => Some(linkify(url)),
        LinkAction::EmailAddress(email) => Some(format!("mailto:{email}")),
        LinkAction::PhoneNumber(phone) => Some(format!("tel:{phone}")),
        LinkAction::TextUrl(url) => Some(url.clone()),
        LinkAction::Mention(text) => {
            let username = text.strip_prefix('@').unwrap_or(text);
            if username.is_empty() {
                None
            } else {
                Some(format!("{MENTION_URI_PREFIX}{}", percent_encode(username)))
            }
        }
        LinkAction::Hashtag(text) => Some(format!("{HASHTAG_URI_PREFIX}{}", percent_encode(text))),
        LinkAction::MentionName(user_id) => Some(format!("{USER_URI_PREFIX}{user_id}")),
        LinkAction::Cashtag(_)
        | LinkAction::BotCommand(_)
        | LinkAction::BankCardNumber(_)
        | LinkAction::MediaTimestamp(_) => None,
    }
}

fn percent_encode(value: &str) -> String {
    let mut encoded = String::new();

    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }

    encoded
}

fn percent_decode(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;

    while index < bytes.len() {
        if bytes[index] == b'%' {
            let high = (bytes.get(index + 1).copied()? as char).to_digit(16)?;
            let low = (bytes.get(index + 2).copied()? as char).to_digit(16)?;
            decoded.push((high * 16 + low) as u8);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }

    String::from_utf8(decoded).ok()
}

#[cfg(test)]
mod tests {
    use tdlib::types::TextEntity;

    use super::*;

    fn entity(offset: i32, length: i32, r#type: TextEntityType) -> TextEntity {
        TextEntity {
            offset,
            length,
            r#type,
        }
    }

    #[test]
    fn flatten_plain_matches_label_text() {
        let formatted = FormattedText {
            text: "Hello quote\ncode\nworld".to_string(),
            entities: vec![
                entity(0, 11, TextEntityType::BlockQuote),
                entity(12, 4, TextEntityType::Pre),
            ],
        };
        let rich = parse(&formatted);
        let flat = flatten(&rich);
        assert_eq!(flat.plain, formatted.text);
        assert_eq!(flat.blocks.len(), 2);
        assert!(matches!(
            flat.blocks[0].kind,
            BlockKind::Quote { depth: 0, .. }
        ));
        assert!(matches!(flat.blocks[1].kind, BlockKind::Code));
        assert!(flat.markup.contains("<tt>code</tt>"));
    }

    #[test]
    fn flatten_nested_quote_spans_are_ordered_outer_first() {
        let formatted = FormattedText {
            text: "outer\ninner".to_string(),
            entities: vec![
                entity(0, 11, TextEntityType::BlockQuote),
                entity(6, 5, TextEntityType::BlockQuote),
            ],
        };
        let flat = flatten(&parse(&formatted));
        assert_eq!(flat.blocks.len(), 2);
        assert_eq!(flat.blocks[0].start, 0);
        assert_eq!(flat.blocks[0].end, 11);
        assert!(matches!(
            flat.blocks[0].kind,
            BlockKind::Quote { depth: 0, .. }
        ));
        assert!(matches!(
            flat.blocks[1].kind,
            BlockKind::Quote { depth: 1, .. }
        ));
    }

    #[test]
    fn flatten_records_spoilers_and_custom_emojis() {
        let formatted = FormattedText {
            text: "a secret emoji b".to_string(),
            entities: vec![
                entity(2, 6, TextEntityType::Spoiler),
                entity(
                    9,
                    5,
                    TextEntityType::CustomEmoji(tdlib::types::TextEntityTypeCustomEmoji {
                        custom_emoji_id: 42,
                    }),
                ),
            ],
        };
        let flat = flatten(&parse(&formatted));
        assert_eq!(flat.plain, "a secret emoji b");
        assert_eq!(flat.spoiler_spans, vec![SpoilerSpan { start: 2, end: 8 }]);
        assert_eq!(
            flat.emoji_spans,
            vec![EmojiSpan {
                start: 9,
                end: 14,
                id: 42
            }]
        );
        assert_eq!(flat.markup, "a secret emoji b");
    }

    #[test]
    fn flatten_renders_mentions_and_hashtags_as_links() {
        let formatted = FormattedText {
            text: "@alice #rust Bob".to_string(),
            entities: vec![
                entity(0, 6, TextEntityType::Mention),
                entity(7, 5, TextEntityType::Hashtag),
                entity(
                    13,
                    3,
                    TextEntityType::MentionName(tdlib::types::TextEntityTypeMentionName {
                        user_id: 42,
                    }),
                ),
            ],
        };
        let flat = flatten(&parse(&formatted));
        assert!(flat
            .markup
            .contains("<a href='papl://mention/alice'>@alice</a>"));
        assert!(flat
            .markup
            .contains("<a href='papl://hashtag/%23rust'>#rust</a>"));
        assert!(flat.markup.contains("<a href='papl://user/42'>Bob</a>"));
        assert_eq!(
            parse_internal_link("papl://mention/alice"),
            Some(InternalLink::Mention("alice".to_string()))
        );
        assert_eq!(
            parse_internal_link("papl://hashtag/%23rust"),
            Some(InternalLink::Hashtag("#rust".to_string()))
        );
        assert_eq!(
            parse_internal_link("papl://user/42"),
            Some(InternalLink::User(42))
        );
    }

    #[test]
    fn internal_links_roundtrip_unicode_and_mention_names() {
        let formatted = FormattedText {
            text: "#тест".to_string(),
            entities: vec![entity(0, 5, TextEntityType::Hashtag)],
        };
        let flat = flatten(&parse(&formatted));
        let href = flat
            .markup
            .split("href='")
            .nth(1)
            .and_then(|value| value.split('\'').next())
            .unwrap();
        assert_eq!(
            parse_internal_link(href),
            Some(InternalLink::Hashtag("#тест".to_string()))
        );

        let formatted = FormattedText {
            text: "Alice".to_string(),
            entities: vec![entity(
                0,
                5,
                TextEntityType::MentionName(tdlib::types::TextEntityTypeMentionName { user_id: 7 }),
            )],
        };
        let flat = flatten(&parse(&formatted));
        assert!(flat.markup.contains("<a href='papl://user/7'>Alice</a>"));
    }

    #[test]
    fn flatten_emoji_offsets_include_escaping_and_utf8() {
        let formatted = FormattedText {
            text: "🙂 <&> 🎉".to_string(),
            entities: vec![
                entity(
                    0,
                    2,
                    TextEntityType::CustomEmoji(tdlib::types::TextEntityTypeCustomEmoji {
                        custom_emoji_id: 1,
                    }),
                ),
                entity(
                    7,
                    2,
                    TextEntityType::CustomEmoji(tdlib::types::TextEntityTypeCustomEmoji {
                        custom_emoji_id: 2,
                    }),
                ),
            ],
        };
        let flat = flatten(&parse(&formatted));
        assert_eq!(flat.emoji_spans.len(), 2);
        assert_eq!(
            &flat.plain[flat.emoji_spans[0].start..flat.emoji_spans[0].end],
            "🙂"
        );
        assert_eq!(
            &flat.plain[flat.emoji_spans[1].start..flat.emoji_spans[1].end],
            "🎉"
        );
        assert!(flat.markup.contains("&lt;&amp;&gt;"));
    }
}
