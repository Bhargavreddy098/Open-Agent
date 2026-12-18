//! Pure presentation model for an assistant turn.
//!
//! Everything the conversation view shows about a response is derived here
//! from recorded execution data: which text came before which activity, what
//! each tool call was doing, which pages were actually read, and what
//! diagnostics the sidecar reported. Nothing in this module reads UI state or
//! invents a count, a source, or a completion the events did not record.

use crate::contracts::{
    AgentReasoningEntry, AgentToolCallEntry, ChatMessage, SidecarSseError, TokenUsage,
    ToolCallStatus, sanitize_detail,
};

/// Tool names that carry a dedicated presentation.
pub const WEB_SEARCH_TOOL: &str = "web_search";
pub const WEB_FETCH_TOOL: &str = "web_fetch";
pub const WEB_CRAWL_TOOL: &str = "web_crawl";

/// One chronological piece of an assistant turn.
#[derive(Debug, Clone, PartialEq)]
pub enum TurnBlock<'a> {
    /// Model text produced between two activities.
    Text(&'a str),
    /// Consecutive tool calls that ran between the same two stretches of text.
    Activity(ActivityGroup<'a>),
}

/// A run of reasoning and tool calls with no model text between them.
#[derive(Debug, Clone, PartialEq)]
pub struct ActivityGroup<'a> {
    pub key: String,
    pub items: Vec<ActivityItem<'a>>,
    pub steps: Vec<ActivityStep<'a>>,
}

/// One chronological entry inside an expanded activity tree.
#[derive(Debug, Clone, PartialEq)]
pub enum ActivityStep<'a> {
    Reasoning(ReasoningPresentation<'a>),
    Tool(ActivityItem<'a>),
}

/// One reasoning ("Thought process") step inside an activity group.
#[derive(Debug, Clone, PartialEq)]
pub struct ReasoningPresentation<'a> {
    pub key: String,
    pub entry: &'a AgentReasoningEntry,
}

impl ReasoningPresentation<'_> {
    pub fn is_running(&self) -> bool {
        self.entry.is_in_flight()
    }

    pub fn duration_label(&self) -> Option<String> {
        let finished = self.entry.finished_at?;
        let elapsed = finished.saturating_sub(self.entry.started_at);
        if elapsed == 0 {
            return None;
        }
        Some(format_compact_seconds(elapsed))
    }

    pub fn label(&self) -> String {
        if self.is_running() {
            return "Thinking".to_owned();
        }
        match self.duration_label() {
            Some(duration) => format!("Thought process {duration}"),
            None => "Thought process".to_owned(),
        }
    }

    pub fn bounded_text(&self) -> String {
        truncate(self.entry.text.trim(), 2_000)
    }
}

/// Compact pill-style summary for rendering a tool row inside the activity tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolRowView {
    pub verb: String,
    pub pill: Option<String>,
    pub detail: Option<String>,
}

/// One tool call with its derived, human-readable presentation.
#[derive(Debug, Clone, PartialEq)]
pub struct ActivityItem<'a> {
    pub key: String,
    pub tool: &'a AgentToolCallEntry,
    pub presentation: ToolPresentation,
}

/// The presentation a tool call's name and payloads add up to.
#[derive(Debug, Clone, PartialEq)]
pub enum ToolPresentation {
    WebSearch(SearchPresentation),
    WebFetch(FetchPresentation),
    WebCrawl(CrawlPresentation),
    Generic(GenericPresentation),
}

/// A search call: the query and the results the tool actually returned.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchPresentation {
    pub query: String,
    pub results: Vec<WebResource>,
    pub partial: bool,
    /// Ranking strategy the provider reported, when it was not the default.
    pub ranking: Option<String>,
}

/// A fetch call: the page it targeted and the title it reported back.
#[derive(Debug, Clone, PartialEq)]
pub struct FetchPresentation {
    pub url: String,
    pub domain: String,
    /// Every URL the call fetched: one for a single fetch, several for bulk.
    pub urls: Vec<String>,
    pub title: Option<String>,
    pub truncated: bool,
    pub focus: Option<String>,
    pub pdf: bool,
}

/// A crawl call: the site it explored and the pages it actually returned.
#[derive(Debug, Clone, PartialEq)]
pub struct CrawlPresentation {
    pub url: String,
    pub domain: String,
    pub focus: Option<String>,
    pub pages: Vec<WebResource>,
    pub discover_only: bool,
    pub truncated: bool,
}

/// Any other tool, named by its tool name.
#[derive(Debug, Clone, PartialEq)]
pub struct GenericPresentation {
    pub display_name: String,
}

/// One search result or fetched page reduced to what the UI shows.
#[derive(Debug, Clone, PartialEq)]
pub struct WebResource {
    pub title: String,
    pub url: String,
    pub domain: String,
    pub snippet: Option<String>,
}

/// Sources a response touched, kept apart by how they entered the turn.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SourceCollection {
    /// Pages a `web_fetch` call actually retrieved.
    pub read: Vec<SourceEntry>,
    /// Search results the searches returned that were not fetched.
    pub found: Vec<SourceEntry>,
}

impl SourceCollection {
    pub fn is_empty(&self) -> bool {
        self.read.is_empty() && self.found.is_empty()
    }

    pub fn total(&self) -> usize {
        self.read.len() + self.found.len()
    }
}

/// One row of the Sources surface.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceEntry {
    pub url: String,
    pub title: String,
    pub domain: String,
    pub description: Option<String>,
}

/// Execution metadata shown on request in the Response details surface.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ResponseDetails {
    pub provider: Option<String>,
    pub model: Option<String>,
    pub usage: Option<TokenUsage>,
    pub duration_ms: Option<u64>,
    pub turns: Option<u32>,
    pub tool_calls: usize,
    pub finish_reason: Option<String>,
}

impl ResponseDetails {
    /// Whether there is anything real to show.
    pub fn has_any(&self) -> bool {
        self.provider.is_some()
            || self.model.is_some()
            || self.usage.is_some()
            || self.duration_ms.is_some()
            || self.turns.is_some()
            || self.tool_calls > 0
            || self.finish_reason.is_some()
    }

    /// Label/value rows in display order, omitting anything not reported.
    pub fn rows(&self) -> Vec<DetailRow> {
        let mut rows = Vec::new();
        if self.provider.is_some() || self.model.is_some() {
            let value = match (&self.provider, &self.model) {
                (Some(provider), Some(model)) => format!("{provider} / {model}"),
                (None, Some(model)) => model.clone(),
                (Some(provider), None) => provider.clone(),
                (None, None) => String::new(),
            };
            rows.push(DetailRow::new("model", "Model", value));
        }
        if let Some(usage) = &self.usage {
            if let Some(input) = usage.input_tokens {
                rows.push(DetailRow::new(
                    "input-tokens",
                    "Input tokens",
                    group_digits(input),
                ));
            }
            if let Some(output) = usage.output_tokens {
                rows.push(DetailRow::new(
                    "output-tokens",
                    "Output tokens",
                    group_digits(output),
                ));
            }
            if let Some(total) = usage.total() {
                rows.push(DetailRow::new(
                    "total-tokens",
                    "Total tokens",
                    group_digits(total),
                ));
            }
            if let Some(reasoning) = usage.reasoning_tokens {
                rows.push(DetailRow::new(
                    "reasoning-tokens",
                    "Reasoning tokens",
                    group_digits(reasoning),
                ));
            }
            if let Some(cached) = usage.cache_read_input_tokens {
                rows.push(DetailRow::new(
                    "cached-input-tokens",
                    "Cached input tokens",
                    group_digits(cached),
                ));
            }
            if let Some(written) = usage.cache_write_input_tokens {
                rows.push(DetailRow::new(
                    "cache-write-tokens",
                    "Cache write tokens",
                    group_digits(written),
                ));
            }
            if let Some(context) = usage.context_tokens {
                rows.push(DetailRow::new(
                    "context-tokens",
                    "Context tokens",
                    group_digits(context),
                ));
            }
            if let Some(cost) = usage.cost_label() {
                rows.push(DetailRow::new("cost", "Cost", cost));
            }
        }
        if let Some(duration_ms) = self.duration_ms {
            rows.push(DetailRow::new(
                "duration",
                "Execution duration",
                format_duration(duration_ms),
            ));
        }
        if let Some(turns) = self.turns.filter(|turns| *turns > 0) {
            rows.push(DetailRow::new("turns", "Agent turns", turns.to_string()));
        }
        if self.tool_calls > 0 {
            rows.push(DetailRow::new(
                "tool-calls",
                "Tool calls",
                self.tool_calls.to_string(),
            ));
        }
        if let Some(reason) = &self.finish_reason {
            rows.push(DetailRow::new(
                "finish-reason",
                "Finish reason",
                reason.clone(),
            ));
        }
        rows
    }
}

/// One row of the Response details surface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetailRow {
    /// Stable key for the row's element id.
    pub id: &'static str,
    pub label: &'static str,
    pub value: String,
}

impl DetailRow {
    fn new(id: &'static str, label: &'static str, value: String) -> Self {
        Self { id, label, value }
    }
}

/// Splits an assistant message into text and activity in execution order.
///
/// A tool call is anchored at the length of the text that preceded it, so the
/// result is exactly the order the run produced: text, the calls that ran
/// after it, then the text that followed. Consecutive calls with no text
/// between them form one group.
pub fn turn_blocks(message: &ChatMessage) -> Vec<TurnBlock<'_>> {
    let content = message.content.as_str();
    let visible_reasoning: Vec<&AgentReasoningEntry> = message
        .reasoning_steps
        .iter()
        .filter(|step| step.is_in_flight() || !step.text.trim().is_empty())
        .collect();

    if message.tool_calls.is_empty() && visible_reasoning.is_empty() {
        return match trimmed(content) {
            Some(text) => vec![TurnBlock::Text(text)],
            None => Vec::new(),
        };
    }

    let mut blocks = Vec::new();
    let mut cursor = 0usize;
    let mut tool_ix = 0usize;
    let mut reasoning_ix = 0usize;

    while tool_ix < message.tool_calls.len() || reasoning_ix < visible_reasoning.len() {
        let next_tool_offset = message
            .tool_calls
            .get(tool_ix)
            .map(|tool| boundary_offset(content, tool.text_offset, cursor));
        let next_reasoning_offset = visible_reasoning
            .get(reasoning_ix)
            .map(|step| boundary_offset(content, step.text_offset, cursor));
        let offset = match (next_tool_offset, next_reasoning_offset) {
            (Some(a), Some(b)) => a.min(b),
            (Some(a), None) => a,
            (None, Some(b)) => b,
            (None, None) => break,
        };

        if offset > cursor {
            if let Some(text) = trimmed(&content[cursor..offset]) {
                blocks.push(TurnBlock::Text(text));
            }
            cursor = offset;
        }

        let mut items = Vec::new();
        let mut steps = Vec::new();
        let mut first_tool_key = String::new();
        let mut first_reasoning_key = String::new();

        while reasoning_ix < visible_reasoning.len() {
            let step = visible_reasoning[reasoning_ix];
            if boundary_offset(content, step.text_offset, cursor) != offset {
                break;
            }
            let r_key = reasoning_key(step);
            if first_reasoning_key.is_empty() {
                first_reasoning_key = r_key.clone();
            }
            steps.push(ActivityStep::Reasoning(ReasoningPresentation {
                key: r_key,
                entry: step,
            }));
            reasoning_ix += 1;
        }

        while tool_ix < message.tool_calls.len() {
            let tool = &message.tool_calls[tool_ix];
            if boundary_offset(content, tool.text_offset, cursor) != offset {
                break;
            }
            let item_key = tool_key(tool);
            if first_tool_key.is_empty() {
                first_tool_key = item_key.clone();
            }
            let item = ActivityItem {
                presentation: present_tool(tool),
                key: item_key,
                tool,
            };
            items.push(item.clone());
            steps.push(ActivityStep::Tool(item));
            tool_ix += 1;
        }

        let key = if !first_tool_key.is_empty() {
            format!("group:{first_tool_key}")
        } else {
            format!("group:reasoning:{first_reasoning_key}")
        };
        blocks.push(TurnBlock::Activity(ActivityGroup { key, items, steps }));
    }

    if cursor < content.len()
        && let Some(text) = trimmed(&content[cursor..])
    {
        blocks.push(TurnBlock::Text(text));
    }
    blocks
}

/// Clamps a call's anchor into `content`, never moving before `cursor` and
/// always landing on a character boundary.
fn boundary_offset(content: &str, raw_offset: usize, cursor: usize) -> usize {
    let mut offset = raw_offset.min(content.len()).max(cursor);
    while offset < content.len() && !content.is_char_boundary(offset) {
        offset += 1;
    }
    offset.min(content.len())
}

/// Trims whitespace-only edges so block separators never become empty rows.
fn trimmed(text: &str) -> Option<&str> {
    let trimmed = text.trim_matches(|character: char| character.is_whitespace());
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

/// Stable identity of one tool call in the transcript.
pub fn tool_key(tool: &AgentToolCallEntry) -> String {
    format!("{}:{}", tool.id, tool.turn)
}

/// Stable identity of one reasoning segment in the transcript.
pub fn reasoning_key(step: &AgentReasoningEntry) -> String {
    format!("{}:{}", step.id, step.turn)
}

fn format_compact_seconds(duration_ms: u64) -> String {
    if duration_ms < 1_000 {
        return format!("{duration_ms}ms");
    }
    format!("{:.1}s", duration_ms as f64 / 1_000.0)
}

/// Derives the presentation for one recorded tool call.
pub fn present_tool(tool: &AgentToolCallEntry) -> ToolPresentation {
    match tool.name.as_str() {
        WEB_SEARCH_TOOL => ToolPresentation::WebSearch(search_presentation(tool)),
        WEB_FETCH_TOOL => ToolPresentation::WebFetch(fetch_presentation(tool)),
        WEB_CRAWL_TOOL => ToolPresentation::WebCrawl(crawl_presentation(tool)),
        other => ToolPresentation::Generic(GenericPresentation {
            display_name: humanize(other),
        }),
    }
}

fn search_presentation(tool: &AgentToolCallEntry) -> SearchPresentation {
    let query = tool
        .input
        .as_ref()
        .and_then(|input| string_at(input, &["query"]))
        .unwrap_or_default();
    let output = tool.output.as_ref().filter(|output| is_object(output));
    let results = output
        .and_then(|output| output.get("results"))
        .and_then(|results| results.as_array())
        .map(|results| {
            results
                .iter()
                .filter_map(resource_from_json)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let partial = output
        .and_then(|output| output.get("partial"))
        .and_then(|partial| partial.as_bool())
        .unwrap_or(false);
    let ranking = output
        .and_then(|output| string_at(output, &["ranking"]))
        .filter(|ranking| !ranking.trim().is_empty());
    SearchPresentation {
        query,
        results,
        partial,
        ranking,
    }
}

fn fetch_presentation(tool: &AgentToolCallEntry) -> FetchPresentation {
    let input_url = tool
        .input
        .as_ref()
        .and_then(|input| string_at(input, &["url"]))
        .unwrap_or_default();
    let input_urls = tool
        .input
        .as_ref()
        .and_then(|input| input.get("urls"))
        .and_then(|urls| urls.as_array())
        .map(|urls| {
            urls.iter()
                .filter_map(|url| url.as_str().map(str::to_owned))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let output = tool.output.as_ref().filter(|output| is_object(output));
    // A bulk response lists each page under `results`; a single fetch reports
    // one page at the top level.
    let bulk = output
        .and_then(|output| output.get("results"))
        .and_then(|results| results.as_array());
    let first_bulk = bulk.and_then(|results| results.iter().find(|entry| is_object(entry)));
    let source = first_bulk.or(output);
    let url = source
        .and_then(|value| string_at(value, &["url"]))
        .or_else(|| {
            if input_url.is_empty() {
                None
            } else {
                Some(input_url.clone())
            }
        })
        .unwrap_or_default();
    let title = bulk
        .map(|results| {
            results
                .iter()
                .filter_map(|entry| string_at(entry, &["title"]))
                .find(|title| !title.trim().is_empty())
        })
        .unwrap_or_else(|| {
            output
                .and_then(|output| string_at(output, &["title"]))
                .filter(|title| !title.trim().is_empty())
        });
    let truncated = bulk
        .map(|results| {
            results
                .iter()
                .any(|entry| entry.get("truncated").and_then(|value| value.as_bool()) == Some(true))
        })
        .unwrap_or_else(|| {
            output
                .and_then(|output| output.get("truncated"))
                .and_then(|truncated| truncated.as_bool())
                .unwrap_or(false)
        });
    let mut urls: Vec<String> = input_urls;
    if !url.is_empty() && !urls.contains(&url) {
        urls.insert(0, url.clone());
    }
    let pdf = source
        .and_then(|value| string_at(value, &["pageType"]))
        .is_some_and(|page_type| page_type == "pdf")
        || urls.iter().any(|candidate| is_pdf_url(candidate));
    let focus = tool
        .input
        .as_ref()
        .and_then(|input| string_at(input, &["focus"]))
        .filter(|focus| !focus.trim().is_empty());
    FetchPresentation {
        domain: domain_of(&url),
        url,
        urls,
        title,
        truncated,
        focus,
        pdf,
    }
}

fn crawl_presentation(tool: &AgentToolCallEntry) -> CrawlPresentation {
    let input_url = tool
        .input
        .as_ref()
        .and_then(|input| string_at(input, &["url"]))
        .unwrap_or_default();
    let output = tool.output.as_ref().filter(|output| is_object(output));
    let url = output
        .and_then(|output| string_at(output, &["startUrl"]))
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| input_url.clone());
    let pages = output
        .and_then(|output| output.get("pages"))
        .and_then(|pages| pages.as_array())
        .map(|pages| {
            pages
                .iter()
                .filter_map(|entry| {
                    let page_url = string_at(entry, &["url"])?;
                    let title = string_at(entry, &["title"])
                        .filter(|title| !title.trim().is_empty())
                        .unwrap_or_else(|| domain_of(&page_url));
                    Some(WebResource {
                        domain: normalize_domain(&domain_of(&page_url)),
                        url: page_url,
                        title,
                        snippet: None,
                    })
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let discover_only = output
        .and_then(|output| output.get("discoverOnly"))
        .and_then(|value| value.as_bool())
        .unwrap_or(false);
    let truncated = output
        .and_then(|output| output.get("truncated"))
        .is_some_and(|value| {
            ["byBudget", "byMaxPages", "byTime"]
                .iter()
                .any(|key| value.get(*key).and_then(|flag| flag.as_bool()) == Some(true))
        });
    let focus = tool
        .input
        .as_ref()
        .and_then(|input| string_at(input, &["focus"]))
        .filter(|focus| !focus.trim().is_empty());
    CrawlPresentation {
        domain: domain_of(&url),
        url,
        focus,
        pages,
        discover_only,
        truncated,
    }
}

/// True when a URL names a PDF document by its path.
fn is_pdf_url(url: &str) -> bool {
    url::Url::parse(url)
        .ok()
        .map(|parsed| parsed.path().to_ascii_lowercase().ends_with(".pdf"))
        .unwrap_or(false)
}

fn resource_from_json(value: &serde_json::Value) -> Option<WebResource> {
    let url = string_at(value, &["url"])?;
    let title = string_at(value, &["title"]).unwrap_or_else(|| domain_of(&url));
    let domain = string_at(value, &["domain"]).unwrap_or_else(|| domain_of(&url));
    let snippet = string_at(value, &["snippet"]).filter(|snippet| !snippet.trim().is_empty());
    Some(WebResource {
        title,
        url,
        domain: normalize_domain(&domain),
        snippet,
    })
}

/// True when the value is a plain JSON object, not an error string or null.
fn is_object(value: &serde_json::Value) -> bool {
    value.is_object() && value.get("error").is_none()
}

fn string_at(value: &serde_json::Value, path: &[&str]) -> Option<String> {
    let mut current = value;
    for key in path {
        current = current.get(*key)?;
    }
    current.as_str().map(str::to_owned)
}

/// Host portion of a URL, without a leading `www.`.
pub fn domain_of(url: &str) -> String {
    let host = url::Url::parse(url)
        .ok()
        .and_then(|parsed| parsed.host_str().map(str::to_owned))
        .unwrap_or_else(|| url.to_owned());
    normalize_domain(&host)
}

fn normalize_domain(domain: &str) -> String {
    let lowered = domain.trim().to_ascii_lowercase();
    lowered
        .strip_prefix("www.")
        .map(str::to_owned)
        .unwrap_or(lowered)
}

/// Relative time a human reads in a sentence, e.g. "vercel.com" or "3 sources".
pub fn plural(count: usize, singular: &str, plural: &str) -> String {
    if count == 1 {
        format!("1 {singular}")
    } else {
        format!("{count} {plural}")
    }
}

fn humanize(tool_name: &str) -> String {
    let words: Vec<String> = tool_name
        .split(['_', '-', '.'])
        .filter(|part| !part.is_empty())
        .map(str::to_lowercase)
        .collect();
    if words.is_empty() {
        return "tool".to_owned();
    }
    words.join(" ")
}

/// Sources a message touched: pages it read, and search results it did not.
pub fn collect_sources(message: &ChatMessage) -> SourceCollection {
    let mut collection = SourceCollection::default();
    // Fetched pages are collected first so a search hit for a page the
    // assistant read is listed once, under the pages it read.
    for tool in &message.tool_calls {
        if tool.status != ToolCallStatus::Complete {
            continue;
        }
        let Some(output) = tool.output.as_ref().filter(|output| is_object(output)) else {
            continue;
        };
        if tool.name == WEB_FETCH_TOOL {
            // A single fetch reports one page at the top level; a bulk fetch
            // reports each page under `results`.
            let mut pages: Vec<(String, String)> = Vec::new();
            let single_url = string_at(output, &["url"]).or_else(|| {
                tool.input
                    .as_ref()
                    .and_then(|input| string_at(input, &["url"]))
            });
            if let Some(url) = single_url {
                let title = string_at(output, &["title"])
                    .filter(|title| !title.trim().is_empty())
                    .unwrap_or_else(|| domain_of(&url));
                pages.push((url, title));
            }
            for result in output
                .get("results")
                .and_then(|results| results.as_array())
                .cloned()
                .unwrap_or_default()
            {
                let Some(url) = string_at(&result, &["url"]) else {
                    continue;
                };
                let title = string_at(&result, &["title"])
                    .filter(|title| !title.trim().is_empty())
                    .unwrap_or_else(|| domain_of(&url));
                pages.push((url, title));
            }
            for (url, title) in pages {
                let key = source_key(&url);
                if collection
                    .read
                    .iter()
                    .any(|entry| source_key(&entry.url) == key)
                {
                    continue;
                }
                collection.read.push(SourceEntry {
                    domain: domain_of(&url),
                    url,
                    title,
                    description: None,
                });
            }
        }
        if tool.name == WEB_CRAWL_TOOL {
            let pages = output
                .get("pages")
                .and_then(|pages| pages.as_array())
                .cloned()
                .unwrap_or_default();
            for page in &pages {
                let Some(url) = string_at(page, &["url"]) else {
                    continue;
                };
                let key = source_key(&url);
                if collection
                    .read
                    .iter()
                    .any(|entry| source_key(&entry.url) == key)
                {
                    continue;
                }
                let domain = domain_of(&url);
                let title = string_at(page, &["title"])
                    .filter(|title| !title.trim().is_empty())
                    .unwrap_or_else(|| domain.clone());
                collection.read.push(SourceEntry {
                    url,
                    title,
                    domain,
                    description: None,
                });
            }
        }
    }
    for tool in &message.tool_calls {
        if tool.name != WEB_SEARCH_TOOL || tool.status != ToolCallStatus::Complete {
            continue;
        }
        let Some(output) = tool.output.as_ref().filter(|output| is_object(output)) else {
            continue;
        };
        let results = output
            .get("results")
            .and_then(|results| results.as_array())
            .cloned()
            .unwrap_or_default();
        for result in &results {
            let Some(resource) = resource_from_json(result) else {
                continue;
            };
            let key = source_key(&resource.url);
            let already_read = collection
                .read
                .iter()
                .any(|entry| source_key(&entry.url) == key);
            let already_found = collection
                .found
                .iter()
                .any(|entry| source_key(&entry.url) == key);
            if already_read || already_found {
                continue;
            }
            collection.found.push(SourceEntry {
                url: resource.url,
                title: resource.title,
                domain: resource.domain,
                description: resource.snippet.map(|snippet| truncate(&snippet, 180)),
            });
        }
    }
    collection
}

/// Identity of a page across a search result and a fetch of the same site.
///
/// Scheme and a leading `www.` are presentation details, so both are dropped;
/// path and query still distinguish different pages.
fn source_key(url: &str) -> String {
    let Ok(parsed) = url::Url::parse(url) else {
        return url.to_owned();
    };
    let host = normalize_domain(parsed.host_str().unwrap_or_default());
    let path = parsed.path().trim_end_matches('/');
    match parsed.query() {
        Some(query) => format!("{host}{path}?{query}"),
        None => format!("{host}{path}"),
    }
}

/// A short, human notice for a response that did not finish normally.
///
/// The title names what happened; the detail says what it means for the reply.
/// Provider and transport payloads never reach the main conversation.
pub fn error_notice(error: &SidecarSseError) -> (String, String) {
    let code = error.code.as_deref().unwrap_or_default();
    if error.kind == "restart" {
        return (
            "Response interrupted".to_owned(),
            "The local runtime restarted while this reply was streaming.".to_owned(),
        );
    }
    if code == "STREAM_INTERRUPTED" {
        return (
            "The connection ended early".to_owned(),
            "This reply may be incomplete. Try again.".to_owned(),
        );
    }
    let detail = sanitize_detail(error.message.trim());
    let detail = truncate(&detail, 200);
    match error.kind.as_str() {
        "provider" => (
            "The model provider couldn't answer".to_owned(),
            if detail.is_empty() {
                "Check the selected model and provider connection, then try again.".to_owned()
            } else {
                detail
            },
        ),
        "cancelled" | "canceled" => ("Response cancelled".to_owned(), String::new()),
        _ => (
            "Couldn't finish this response".to_owned(),
            if detail.is_empty() {
                "Try again in a moment.".to_owned()
            } else {
                detail
            },
        ),
    }
}

/// Live state line for the response that is still streaming, derived from what
/// it is actually doing: a running tool, waiting on the model, or writing.
pub fn live_status(message: &ChatMessage) -> Option<String> {
    if !message.is_streaming {
        return None;
    }
    if let Some(tool) = message
        .tool_calls
        .iter()
        .rev()
        .find(|tool| tool.is_in_flight())
    {
        return Some(present_tool_item(tool).title());
    }
    if message.content.trim().is_empty() {
        return Some("Thinking".to_owned());
    }
    Some("Writing".to_owned())
}

/// Presentation of one tool entry without borrowing a whole message.
fn present_tool_item(tool: &AgentToolCallEntry) -> ActivityItem<'_> {
    ActivityItem {
        key: tool_key(tool),
        tool,
        presentation: present_tool(tool),
    }
}

/// Execution metadata recorded for a finished response.
pub fn response_details(message: &ChatMessage) -> ResponseDetails {
    let metadata = message.metadata.as_ref();
    let run = message.agent_run.as_ref();
    ResponseDetails {
        provider: metadata.map(|metadata| metadata.provider_id.clone()),
        model: metadata.map(|metadata| metadata.model_id.clone()),
        usage: message.usage.clone(),
        duration_ms: run.and_then(|run| run.duration_ms),
        turns: run.map(|run| run.turn).filter(|turns| *turns > 0),
        tool_calls: message.tool_calls.len(),
        finish_reason: run
            .and_then(|run| run.finish.as_ref())
            .map(|finish| finish.reason.clone()),
    }
}

/// Formats a duration the way a person reads it.
pub fn format_duration(duration_ms: u64) -> String {
    if duration_ms < 1_000 {
        return format!("{duration_ms} ms");
    }
    format!("{:.1} s", duration_ms as f64 / 1_000.0)
}

/// Groups thousands so long token counts stay scannable.
pub fn group_digits(value: u64) -> String {
    let digits = value.to_string();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, character) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(character);
    }
    grouped
}

/// Bounded, readable input payload for the inspection view.
pub fn inspection_input(tool: &AgentToolCallEntry) -> String {
    bounded_payload(tool.input.as_ref())
}

/// Bounded output payload for the inspection view.
///
/// A fetched page's extracted text is bulky by design, so it is replaced by
/// its length; the rest of the recorded payload stays inspectable.
pub fn inspection_output(tool: &AgentToolCallEntry) -> String {
    let Some(output) = tool.output.as_ref() else {
        return "No output was recorded.".to_owned();
    };
    bounded_payload(Some(&without_bulky_content(output)))
}

fn without_bulky_content(value: &serde_json::Value) -> serde_json::Value {
    let Some(object) = value.as_object() else {
        return value.clone();
    };
    let Some(content) = object.get("content").and_then(|content| content.as_str()) else {
        return value.clone();
    };
    if content.chars().count() <= 200 {
        return value.clone();
    }
    let mut bounded = object.clone();
    bounded.insert(
        "content".to_owned(),
        serde_json::Value::String(format!(
            "[{} characters of page content omitted]",
            content.chars().count()
        )),
    );
    serde_json::Value::Object(bounded)
}

fn bounded_payload(value: Option<&serde_json::Value>) -> String {
    let Some(value) = value else {
        return "—".to_owned();
    };
    match serde_json::to_string_pretty(value) {
        Ok(text) => truncate(&text, 1_400),
        Err(_) => "—".to_owned(),
    }
}

/// Shortens a long string for a one-line label, keeping it on a word if it can.
pub fn truncate(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_owned();
    }
    let mut shortened: String = text.chars().take(limit.saturating_sub(1)).collect();
    shortened.push('…');
    shortened
}

/// A URL shortened for display while the full destination stays in the tooltip.
pub fn display_url(url: &str) -> String {
    let Ok(parsed) = url::Url::parse(url) else {
        return truncate(url, 64);
    };
    let host = parsed.host_str().unwrap_or_default();
    let host = host.strip_prefix("www.").unwrap_or(host);
    let path = parsed.path().trim_end_matches('/');
    let mut shown = if path.is_empty() || path == "/" {
        host.to_owned()
    } else {
        format!("{host}{path}")
    };
    if let Some(query) = parsed.query() {
        shown.push('?');
        shown.push_str(query);
    }
    truncate(&shown, 64)
}

impl ActivityItem<'_> {
    pub fn is_running(&self) -> bool {
        self.tool.status == ToolCallStatus::Running
    }

    pub fn is_error(&self) -> bool {
        self.tool.status == ToolCallStatus::Error
    }

    /// Human-readable state line for this call in its current status.
    pub fn title(&self) -> String {
        let running = self.is_running();
        let error = self.is_error();
        match &self.presentation {
            ToolPresentation::WebSearch(search) => {
                if running {
                    return "Searching the web".to_owned();
                }
                if error {
                    return "Couldn't search the web".to_owned();
                }
                let count = search.results.len();
                let base = if count == 0 {
                    "Searched the web · no results".to_owned()
                } else {
                    format!("Searched the web · {}", plural(count, "result", "results"))
                };
                match search.ranking.as_deref() {
                    Some("neural") => format!("{base} · ranked for meaning"),
                    _ => base,
                }
            }
            ToolPresentation::WebFetch(fetch) => {
                if running {
                    if fetch.pdf {
                        return "Reading a PDF".to_owned();
                    }
                    if fetch.domain.is_empty() {
                        return "Reading a page".to_owned();
                    }
                    return format!("Reading {}", fetch.domain);
                }
                if error {
                    return format!("Couldn't read {}", fetch.domain);
                }
                if fetch.urls.len() > 1 {
                    return format!("Read {}", plural(fetch.urls.len(), "page", "pages"));
                }
                let name = fetch.title.clone().unwrap_or_else(|| fetch.domain.clone());
                format!("Read {}", truncate(&name, 80))
            }
            ToolPresentation::WebCrawl(crawl) => {
                if running {
                    if crawl.domain.is_empty() {
                        return "Exploring a website".to_owned();
                    }
                    return format!("Exploring {}", crawl.domain);
                }
                if error {
                    return format!("Couldn't explore {}", crawl.domain);
                }
                if crawl.discover_only {
                    format!("Mapped {}", plural(crawl.pages.len(), "page", "pages"))
                } else {
                    format!("Explored {}", plural(crawl.pages.len(), "page", "pages"))
                }
            }
            ToolPresentation::Generic(generic) => {
                if running {
                    format!("Running {}", generic.display_name)
                } else if error {
                    format!("Couldn't complete {}", generic.display_name)
                } else {
                    format!("Ran {}", generic.display_name)
                }
            }
        }
    }

    /// Supporting line: the query, the query-site, or the page domain.
    pub fn subtitle(&self) -> Option<String> {
        match &self.presentation {
            ToolPresentation::WebSearch(search) if !search.query.is_empty() => {
                Some(truncate(&search.query, 90))
            }
            ToolPresentation::WebSearch(_) => None,
            ToolPresentation::WebFetch(fetch) => {
                if let Some(focus) = &fetch.focus {
                    return Some(format!("focused on {}", truncate(focus, 80)));
                }
                if self.is_running() {
                    None
                } else if fetch.urls.len() > 1 {
                    Some(format!("{} pages", fetch.urls.len()))
                } else {
                    Some(display_url(&fetch.url))
                }
            }
            ToolPresentation::WebCrawl(crawl) => {
                if let Some(focus) = &crawl.focus {
                    Some(format!("focused on {}", truncate(focus, 80)))
                } else if !crawl.domain.is_empty() {
                    Some(crawl.domain.clone())
                } else {
                    None
                }
            }
            ToolPresentation::Generic(_) => None,
        }
    }

    /// Short readable reason a failed call shows inline, when one was recorded.
    pub fn error_detail(&self) -> Option<String> {
        if !self.is_error() {
            return None;
        }
        let output = self.tool.output.as_ref()?;
        if let Some(message) = output.get("error").and_then(|error| error.as_str()) {
            return Some(truncate(message, 160));
        }
        None
    }

    /// Verb, inline pill target, and trailing metadata for the tree view.
    pub fn row_view(&self) -> ToolRowView {
        let running = self.is_running();
        let error = self.is_error();
        match &self.presentation {
            ToolPresentation::WebSearch(search) => {
                let verb = if running {
                    "Searching"
                } else if error {
                    "Search failed"
                } else {
                    "Search"
                };
                let pill =
                    (!search.query.trim().is_empty()).then(|| truncate(search.query.trim(), 64));
                let detail = if running || error {
                    None
                } else if search.results.is_empty() {
                    Some("no results".to_owned())
                } else {
                    Some(plural(search.results.len(), "result", "results"))
                };
                ToolRowView {
                    verb: verb.to_owned(),
                    pill,
                    detail,
                }
            }
            ToolPresentation::WebFetch(fetch) => {
                let verb = if running {
                    if fetch.pdf { "Reading PDF" } else { "Reading" }
                } else if error {
                    "Read failed"
                } else if fetch.pdf {
                    "Read PDF"
                } else {
                    "Read"
                };
                let target = if !running && !error {
                    fetch
                        .title
                        .as_deref()
                        .filter(|title| !title.trim().is_empty())
                        .map(|title| truncate(title.trim(), 56))
                        .or_else(|| (!fetch.url.is_empty()).then(|| display_url(&fetch.url)))
                } else if !fetch.domain.is_empty() {
                    Some(fetch.domain.clone())
                } else {
                    None
                };
                let detail =
                    (!running && !error && fetch.title.is_some() && !fetch.domain.is_empty())
                        .then(|| fetch.domain.clone());
                ToolRowView {
                    verb: verb.to_owned(),
                    pill: target,
                    detail,
                }
            }
            ToolPresentation::WebCrawl(crawl) => {
                let verb = if running {
                    "Exploring"
                } else if error {
                    "Crawl failed"
                } else if crawl.discover_only {
                    "Mapped"
                } else {
                    "Explored"
                };
                let pill = (!crawl.domain.is_empty()).then(|| crawl.domain.clone());
                let detail = if running || error {
                    None
                } else {
                    Some(plural(crawl.pages.len(), "page", "pages"))
                };
                ToolRowView {
                    verb: verb.to_owned(),
                    pill,
                    detail,
                }
            }
            ToolPresentation::Generic(generic) => {
                let verb = if running {
                    format!("Running {}", generic.display_name)
                } else if error {
                    format!("Failed {}", generic.display_name)
                } else {
                    generic.display_name.clone()
                };
                let pill = primary_input_pill(self.tool.input.as_ref());
                ToolRowView {
                    verb,
                    pill,
                    detail: None,
                }
            }
        }
    }
}

fn primary_input_pill(input: Option<&serde_json::Value>) -> Option<String> {
    let obj = input?.as_object()?;
    for key in ["command", "query", "url", "path", "text", "message"] {
        if let Some(value) = obj.get(key).and_then(|value| value.as_str()) {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                return Some(truncate(trimmed, 64));
            }
        }
    }
    None
}

impl ActivityGroup<'_> {
    pub fn is_running(&self) -> bool {
        self.items.iter().any(ActivityItem::is_running)
            || self.steps.iter().any(|step| match step {
                ActivityStep::Reasoning(reasoning) => reasoning.is_running(),
                ActivityStep::Tool(item) => item.is_running(),
            })
    }

    pub fn failed_count(&self) -> usize {
        self.items.iter().filter(|item| item.is_error()).count()
    }

    pub fn has_error(&self) -> bool {
        self.failed_count() > 0
    }

    /// True when every call in the group is a web research tool.
    pub fn is_research(&self) -> bool {
        !self.items.is_empty()
            && self.items.iter().all(|item| {
                matches!(
                    item.presentation,
                    ToolPresentation::WebSearch(_)
                        | ToolPresentation::WebFetch(_)
                        | ToolPresentation::WebCrawl(_)
                )
            })
    }

    /// Pages the group actually retrieved: fetched and crawled alike.
    fn fetched_count(&self) -> usize {
        self.items
            .iter()
            .filter(|item| !item.is_error())
            .map(|item| match &item.presentation {
                ToolPresentation::WebFetch(fetch) => fetch.urls.len().max(1),
                ToolPresentation::WebCrawl(crawl) if !crawl.discover_only => crawl.pages.len(),
                _ => 0,
            })
            .sum()
    }

    /// One-line state of the whole group: live while running, factual when done.
    pub fn summary(&self) -> String {
        if self.items.is_empty() {
            let running = self.is_running();
            if running {
                return "Thinking".to_owned();
            }
            if let Some(ActivityStep::Reasoning(reasoning)) = self.steps.first() {
                return reasoning.label();
            }
            return "Thought process".to_owned();
        }
        if self.is_running() {
            return if self.is_research() {
                "Researching the web".to_owned()
            } else {
                "Working".to_owned()
            };
        }
        let failed = self.failed_count();
        if failed == self.items.len() {
            return if self.is_research() {
                "Research failed".to_owned()
            } else {
                format!("Couldn't run {}", plural(self.items.len(), "tool", "tools"))
            };
        }
        let base = if self.is_research() {
            let fetched = self.fetched_count();
            if fetched > 0 {
                format!("Researched {}", plural(fetched, "source", "sources"))
            } else {
                let searches = self
                    .items
                    .iter()
                    .filter(|item| {
                        matches!(item.presentation, ToolPresentation::WebSearch(_))
                            && !item.is_error()
                    })
                    .count();
                format!(
                    "Searched the web · {}",
                    plural(searches, "query", "queries")
                )
            }
        } else {
            format!("Ran {}", plural(self.items.len(), "tool", "tools"))
        };
        if failed > 0 {
            format!("{base} · {failed} failed")
        } else {
            base
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contracts::AgentToolCallEntry;

    fn tool(id: &str, name: &str, status: ToolCallStatus, offset: usize) -> AgentToolCallEntry {
        AgentToolCallEntry {
            id: id.to_owned(),
            turn: 1,
            name: name.to_owned(),
            input: None,
            output: None,
            is_error: None,
            provider_executed: None,
            status,
            started_at: 0,
            finished_at: None,
            text_offset: offset,
        }
    }

    fn activity<'a, 'b>(block: &'a TurnBlock<'b>) -> &'a ActivityGroup<'b> {
        match block {
            TurnBlock::Activity(group) => group,
            TurnBlock::Text(_) => unreachable!("expected an activity block"),
        }
    }

    fn message(content: &str, tools: Vec<AgentToolCallEntry>) -> ChatMessage {
        let mut message = ChatMessage::user("req-2", content);
        message.role = crate::contracts::ChatRole::Assistant;
        message.tool_calls = tools;
        message
    }

    #[test]
    fn blocks_follow_the_recorded_order_of_text_and_activity() {
        let search = AgentToolCallEntry {
            input: Some(serde_json::json!({ "query": "vercel ai gateway" })),
            output: Some(serde_json::json!({
                "query": "vercel ai gateway",
                "partial": false,
                "results": [
                    { "title": "AI Gateway", "url": "https://vercel.com/docs/ai-gateway", "domain": "vercel.com", "snippet": "Docs" },
                    { "title": "Pricing", "url": "https://vercel.com/pricing", "domain": "vercel.com", "snippet": "Plans" }
                ]
            })),
            ..tool("c1", WEB_SEARCH_TOOL, ToolCallStatus::Complete, 12)
        };
        let fetch = AgentToolCallEntry {
            input: Some(serde_json::json!({ "url": "https://vercel.com/docs/ai-gateway" })),
            output: Some(serde_json::json!({
                "url": "https://vercel.com/docs/ai-gateway",
                "title": "AI Gateway documentation",
                "content": "# AI Gateway",
                "truncated": false
            })),
            ..tool("c2", WEB_FETCH_TOOL, ToolCallStatus::Complete, 12)
        };
        let message = message("Opening line", vec![search, fetch]);

        let blocks = turn_blocks(&message);
        assert_eq!(blocks.len(), 2, "text then one activity group: {blocks:?}");
        assert_eq!(blocks[0], TurnBlock::Text("Opening line"));
        let group = activity(&blocks[1]);
        assert_eq!(group.items.len(), 2);
        assert_eq!(group.items[0].title(), "Searched the web · 2 results");
        assert_eq!(
            group.items[0].subtitle().as_deref(),
            Some("vercel ai gateway")
        );
        assert_eq!(group.items[1].title(), "Read AI Gateway documentation");
        assert_eq!(group.summary(), "Researched 1 source");
        assert_eq!(group.key, "group:c1:1");
    }

    #[test]
    fn text_after_activity_renders_after_the_group() {
        let search = tool("c1", WEB_SEARCH_TOOL, ToolCallStatus::Complete, 10);
        let message = message("I checked.Answer follows", vec![search]);
        let blocks = turn_blocks(&message);
        assert_eq!(blocks.len(), 3);
        assert_eq!(blocks[0], TurnBlock::Text("I checked."));
        assert_eq!(blocks[2], TurnBlock::Text("Answer follows"));
    }

    #[test]
    fn a_later_call_anchors_after_new_text_and_forms_its_own_group() {
        let first = tool(
            "c1",
            WEB_SEARCH_TOOL,
            ToolCallStatus::Complete,
            "First".len(),
        );
        let second = tool(
            "c2",
            WEB_FETCH_TOOL,
            ToolCallStatus::Running,
            "FirstSecond".len(),
        );
        let message = message("FirstSecond", vec![first, second]);
        let blocks = turn_blocks(&message);
        assert_eq!(blocks.len(), 4);
        assert_eq!(blocks[0], TurnBlock::Text("First"));
        assert!(
            matches!(&blocks[1], TurnBlock::Activity(group) if group.summary() == "Searched the web · 1 query")
        );
        assert_eq!(blocks[2], TurnBlock::Text("Second"));
        let running = activity(&blocks[3]);
        assert_eq!(running.summary(), "Researching the web");
        // A running fetch with no URL yet still names the step, not a site.
        assert_eq!(running.items[0].title(), "Reading a page");
    }

    #[test]
    fn sources_separate_read_pages_from_unfetched_search_results_and_deduplicate() {
        let search = AgentToolCallEntry {
            input: Some(serde_json::json!({ "query": "vercel" })),
            output: Some(serde_json::json!({
                "query": "vercel",
                "results": [
                    { "title": "AI Gateway", "url": "https://www.vercel.com/docs/ai-gateway", "domain": "www.vercel.com", "snippet": "Docs" },
                    { "title": "Pricing", "url": "https://vercel.com/pricing", "domain": "vercel.com", "snippet": "Plans" }
                ]
            })),
            ..tool("c1", WEB_SEARCH_TOOL, ToolCallStatus::Complete, 0)
        };
        let fetch = AgentToolCallEntry {
            input: Some(serde_json::json!({ "url": "https://vercel.com/docs/ai-gateway" })),
            output: Some(serde_json::json!({
                "url": "https://vercel.com/docs/ai-gateway",
                "title": "AI Gateway documentation",
                "content": "# AI Gateway"
            })),
            ..tool("c2", WEB_FETCH_TOOL, ToolCallStatus::Complete, 0)
        };
        let duplicate_fetch = AgentToolCallEntry {
            id: "c3".to_owned(),
            ..fetch.clone()
        };
        let message = message("", vec![search, fetch, duplicate_fetch]);

        let sources = collect_sources(&message);
        assert_eq!(sources.read.len(), 1);
        assert_eq!(sources.read[0].title, "AI Gateway documentation");
        assert_eq!(sources.read[0].domain, "vercel.com");
        assert_eq!(sources.found.len(), 1);
        assert_eq!(sources.found[0].title, "Pricing");
        assert_eq!(sources.total(), 2);
    }

    #[test]
    fn failed_calls_keep_their_error_in_the_group_summary() {
        let failed = AgentToolCallEntry {
            input: Some(serde_json::json!({ "url": "https://example.com/missing" })),
            output: Some(
                serde_json::json!({ "error": "The website did not return readable content." }),
            ),
            is_error: Some(true),
            ..tool("c1", WEB_FETCH_TOOL, ToolCallStatus::Error, 0)
        };
        let message = message("", vec![failed]);
        let blocks = turn_blocks(&message);
        let group = activity(&blocks[0]);
        assert!(group.has_error());
        assert_eq!(group.summary(), "Research failed");
        assert_eq!(group.items[0].title(), "Couldn't read example.com");
        assert_eq!(
            group.items[0].error_detail().as_deref(),
            Some("The website did not return readable content.")
        );
        assert!(collect_sources(&message).is_empty());
    }

    #[test]
    fn details_report_only_recorded_metadata() {
        let mut message = message(
            "hi",
            vec![tool("c1", "fixture_echo", ToolCallStatus::Complete, 0)],
        );
        message.metadata = Some(crate::contracts::AssistantMessageMetadata {
            provider_id: "Anthropic".to_owned(),
            model_id: "claude".to_owned(),
            request_id: "req-2".to_owned(),
            started_at: 0,
        });
        message.usage = Some(TokenUsage {
            input_tokens: Some(1_200),
            output_tokens: Some(345),
            total_tokens: None,
            ..TokenUsage::default()
        });
        message.agent_run = Some(crate::contracts::AgentRunMetadata {
            duration_ms: Some(1_250),
            turn: 2,
            ..crate::contracts::AgentRunMetadata::starting()
        });

        let details = response_details(&message);
        let rows: Vec<(&str, String)> = details
            .rows()
            .into_iter()
            .map(|row| (row.label, row.value))
            .collect();
        assert_eq!(
            rows,
            vec![
                ("Model", "Anthropic / claude".to_owned()),
                ("Input tokens", "1,200".to_owned()),
                ("Output tokens", "345".to_owned()),
                ("Total tokens", "1,545".to_owned()),
                ("Execution duration", "1.2 s".to_owned()),
                ("Agent turns", "2".to_owned()),
                ("Tool calls", "1".to_owned()),
            ]
        );
    }

    #[test]
    fn details_show_meter_fields_and_treat_unknown_cost_as_absent() {
        let mut with_meter = message("hi", Vec::new());
        with_meter.usage = Some(TokenUsage {
            input_tokens: Some(100),
            output_tokens: Some(20),
            reasoning_tokens: Some(0),
            cache_read_input_tokens: Some(40),
            cache_write_input_tokens: Some(5),
            context_tokens: Some(100),
            cost: Some(0.0025),
            ..TokenUsage::default()
        });
        let rows: Vec<(String, String)> = response_details(&with_meter)
            .rows()
            .into_iter()
            .map(|row| (row.id.to_owned(), row.value))
            .collect();
        assert_eq!(
            rows,
            vec![
                ("input-tokens".to_owned(), "100".to_owned()),
                ("output-tokens".to_owned(), "20".to_owned()),
                ("total-tokens".to_owned(), "120".to_owned()),
                ("reasoning-tokens".to_owned(), "0".to_owned()),
                ("cached-input-tokens".to_owned(), "40".to_owned()),
                ("cache-write-tokens".to_owned(), "5".to_owned()),
                ("context-tokens".to_owned(), "100".to_owned()),
                ("cost".to_owned(), "$0.0025".to_owned()),
            ]
        );

        let mut unknown_cost = message("hi", Vec::new());
        unknown_cost.usage = Some(TokenUsage {
            input_tokens: Some(10),
            cost: None,
            ..TokenUsage::default()
        });
        let ids: Vec<String> = response_details(&unknown_cost)
            .rows()
            .into_iter()
            .map(|row| row.id.to_owned())
            .collect();
        assert_eq!(ids, vec!["input-tokens"]);
    }

    #[test]
    fn live_status_reports_the_running_tool_or_the_model_phase() {
        let mut thinking = message("", Vec::new());
        thinking.is_streaming = true;
        assert_eq!(live_status(&thinking).as_deref(), Some("Thinking"));

        thinking.content = "Partial answer".to_owned();
        assert_eq!(live_status(&thinking).as_deref(), Some("Writing"));

        let running = AgentToolCallEntry {
            input: Some(serde_json::json!({ "url": "https://vercel.com/docs" })),
            ..tool("c1", WEB_FETCH_TOOL, ToolCallStatus::Running, 0)
        };
        let mut working = message("Partial answer", vec![running]);
        working.is_streaming = true;
        assert_eq!(live_status(&working).as_deref(), Some("Reading vercel.com"));

        working.is_streaming = false;
        assert_eq!(live_status(&working), None);
    }

    #[test]
    fn error_notices_name_the_outcome_without_raw_payloads() {
        let interrupted = SidecarSseError {
            kind: "transport".to_owned(),
            message: "stream ended".to_owned(),
            is_retryable: true,
            status: None,
            code: Some("STREAM_INTERRUPTED".to_owned()),
        };
        let (title, detail) = error_notice(&interrupted);
        assert_eq!(title, "The connection ended early");
        assert!(detail.contains("incomplete"));

        let provider = SidecarSseError {
            kind: "provider".to_owned(),
            message: "token abcdef0123456789abcdef0123456789abcdef rejected".to_owned(),
            is_retryable: false,
            status: Some(401),
            code: None,
        };
        let (title, detail) = error_notice(&provider);
        assert_eq!(title, "The model provider couldn't answer");
        assert!(!detail.contains("abcdef0123456789"));
    }

    #[test]
    fn inspection_omits_bulky_page_content_but_keeps_the_rest() {
        let fetch = AgentToolCallEntry {
            output: Some(serde_json::json!({
                "url": "https://example.com",
                "title": "Example",
                "content": "x".repeat(500),
                "truncated": false
            })),
            ..tool("c1", WEB_FETCH_TOOL, ToolCallStatus::Complete, 0)
        };
        let output = inspection_output(&fetch);
        assert!(output.contains("500 characters of page content omitted"));
        assert!(!output.contains("xxxxx"));
        assert!(output.contains("https://example.com"));
    }

    #[test]
    fn display_url_shortens_without_losing_the_destination() {
        assert_eq!(
            display_url("https://www.vercel.com/docs/ai-gateway/?tab=api"),
            "vercel.com/docs/ai-gateway?tab=api"
        );
        assert_eq!(display_url("https://example.com"), "example.com");
    }

    #[test]
    fn reasoning_steps_group_with_tools_and_stand_alone_with_duration() {
        let reasoning = AgentReasoningEntry {
            id: "r1".to_owned(),
            turn: 1,
            text: "Checking available search sources".to_owned(),
            is_complete: true,
            started_at: 1_000,
            finished_at: Some(15_700),
            text_offset: 0,
        };
        let mut solo = message("Done", Vec::new());
        solo.reasoning_steps.push(reasoning.clone());
        let solo_blocks = turn_blocks(&solo);
        assert_eq!(solo_blocks.len(), 2);
        let group = activity(&solo_blocks[0]);
        assert_eq!(group.summary(), "Thought process 14.7s");
        assert_eq!(group.steps.len(), 1);

        let search = AgentToolCallEntry {
            input: Some(serde_json::json!({ "query": "openagent" })),
            ..tool("c1", WEB_SEARCH_TOOL, ToolCallStatus::Complete, 0)
        };
        let mut combined = message("Done", vec![search]);
        combined.reasoning_steps.push(reasoning);
        let combined_blocks = turn_blocks(&combined);
        let group = activity(&combined_blocks[0]);
        assert_eq!(group.key, "group:c1:1");
        assert_eq!(group.steps.len(), 2);
        assert!(matches!(group.steps[0], ActivityStep::Reasoning(_)));
        assert!(matches!(group.steps[1], ActivityStep::Tool(_)));
    }

    #[test]
    fn tool_row_view_formats_action_verb_and_pill_target() {
        let search = AgentToolCallEntry {
            input: Some(serde_json::json!({ "query": "rust gpui" })),
            output: Some(serde_json::json!({
                "query": "rust gpui",
                "results": [{ "title": "GPUI", "url": "https://gpui.rs", "domain": "gpui.rs" }]
            })),
            ..tool("c1", WEB_SEARCH_TOOL, ToolCallStatus::Complete, 0)
        };
        let item = ActivityItem {
            key: "c1:1".to_owned(),
            tool: &search,
            presentation: present_tool(&search),
        };
        let row = item.row_view();
        assert_eq!(row.verb, "Search");
        assert_eq!(row.pill.as_deref(), Some("rust gpui"));
        assert_eq!(row.detail.as_deref(), Some("1 result"));
    }

    #[test]
    fn crawl_activity_names_the_site_and_counts_retrieved_pages() {
        let crawl = AgentToolCallEntry {
            input: Some(serde_json::json!({
                "url": "https://docs.example.com/",
                "focus": "authentication"
            })),
            output: Some(serde_json::json!({
                "startUrl": "https://docs.example.com/",
                "pages": [
                    { "url": "https://docs.example.com/docs/auth", "title": "Authentication", "contentOk": true },
                    { "url": "https://docs.example.com/docs/tokens", "title": "Tokens", "contentOk": true }
                ],
                "pagesCrawled": 2,
                "pagesDiscovered": 12,
                "discoverOnly": false,
                "sitemapUsed": true,
                "truncated": { "byBudget": false, "byMaxPages": true, "byTime": false }
            })),
            ..tool("c1", WEB_CRAWL_TOOL, ToolCallStatus::Complete, 0)
        };
        let item = ActivityItem {
            key: "c1:1".to_owned(),
            tool: &crawl,
            presentation: present_tool(&crawl),
        };
        assert_eq!(item.title(), "Explored 2 pages");
        assert_eq!(
            item.subtitle().as_deref(),
            Some("focused on authentication")
        );
        let row = item.row_view();
        assert_eq!(row.verb, "Explored");
        assert_eq!(row.pill.as_deref(), Some("docs.example.com"));
        assert_eq!(row.detail.as_deref(), Some("2 pages"));

        let message = message("", vec![crawl]);
        let blocks = turn_blocks(&message);
        let group = activity(&blocks[0]);
        assert_eq!(group.summary(), "Researched 2 sources");
        let sources = collect_sources(&message);
        assert_eq!(sources.read.len(), 2);
        assert_eq!(sources.read[0].domain, "docs.example.com");
        assert_eq!(sources.read[0].title, "Authentication");
    }

    #[test]
    fn discovery_only_crawl_reports_a_page_map() {
        let crawl = AgentToolCallEntry {
            input: Some(serde_json::json!({ "url": "https://docs.example.com/" })),
            output: Some(serde_json::json!({
                "startUrl": "https://docs.example.com/",
                "pages": [
                    { "url": "https://docs.example.com/a" },
                    { "url": "https://docs.example.com/b" },
                    { "url": "https://docs.example.com/c" }
                ],
                "pagesCrawled": 0,
                "pagesDiscovered": 3,
                "discoverOnly": true,
                "sitemapUsed": true,
                "truncated": { "byBudget": false, "byMaxPages": false, "byTime": false }
            })),
            ..tool("c1", WEB_CRAWL_TOOL, ToolCallStatus::Complete, 0)
        };
        let item = ActivityItem {
            key: "c1:1".to_owned(),
            tool: &crawl,
            presentation: present_tool(&crawl),
        };
        assert_eq!(item.title(), "Mapped 3 pages");
        assert_eq!(item.row_view().verb, "Mapped");
        // A URL map retrieves no page content, so it adds no read sources.
        let message = message("", vec![crawl]);
        let blocks = turn_blocks(&message);
        let group = activity(&blocks[0]);
        assert_eq!(group.summary(), "Searched the web · 0 queries");
    }

    #[test]
    fn pdf_fetch_is_named_as_a_pdf_and_bulk_fetch_lists_every_page() {
        let pdf = AgentToolCallEntry {
            input: Some(serde_json::json!({ "url": "https://example.com/report.pdf" })),
            ..tool("c1", WEB_FETCH_TOOL, ToolCallStatus::Running, 0)
        };
        let running = ActivityItem {
            key: "c1:1".to_owned(),
            tool: &pdf,
            presentation: present_tool(&pdf),
        };
        assert_eq!(running.title(), "Reading a PDF");
        assert_eq!(running.row_view().verb, "Reading PDF");

        let bulk = AgentToolCallEntry {
            input: Some(serde_json::json!({
                "urls": ["https://a.example/one", "https://b.example/two"]
            })),
            output: Some(serde_json::json!({
                "total": 2,
                "successful": 2,
                "results": [
                    { "url": "https://a.example/one", "title": "One", "truncated": false },
                    { "url": "https://b.example/two", "title": "Two", "truncated": false }
                ]
            })),
            ..tool("c2", WEB_FETCH_TOOL, ToolCallStatus::Complete, 0)
        };
        let item = ActivityItem {
            key: "c2:1".to_owned(),
            tool: &bulk,
            presentation: present_tool(&bulk),
        };
        assert_eq!(item.title(), "Read 2 pages");
        assert_eq!(item.subtitle().as_deref(), Some("2 pages"));
        let message = message("Comparing", vec![bulk]);
        assert_eq!(collect_sources(&message).read.len(), 2);
    }

    #[test]
    fn neural_ranking_is_only_shown_when_the_provider_reported_it() {
        let ranked = AgentToolCallEntry {
            input: Some(serde_json::json!({ "query": "vector database" })),
            output: Some(serde_json::json!({
                "query": "vector database",
                "results": [{ "title": "Vectors", "url": "https://x.example/", "domain": "x.example" }],
                "partial": false,
                "ranking": "neural"
            })),
            ..tool("c1", WEB_SEARCH_TOOL, ToolCallStatus::Complete, 0)
        };
        let item = ActivityItem {
            key: "c1:1".to_owned(),
            tool: &ranked,
            presentation: present_tool(&ranked),
        };
        assert_eq!(
            item.title(),
            "Searched the web · 1 result · ranked for meaning"
        );

        let plain = AgentToolCallEntry {
            input: Some(serde_json::json!({ "query": "vector database" })),
            output: Some(serde_json::json!({
                "query": "vector database",
                "results": [{ "title": "Vectors", "url": "https://x.example/", "domain": "x.example" }],
                "partial": false
            })),
            ..tool("c2", WEB_SEARCH_TOOL, ToolCallStatus::Complete, 0)
        };
        let plain_item = ActivityItem {
            key: "c2:1".to_owned(),
            tool: &plain,
            presentation: present_tool(&plain),
        };
        assert_eq!(plain_item.title(), "Searched the web · 1 result");
    }
}
