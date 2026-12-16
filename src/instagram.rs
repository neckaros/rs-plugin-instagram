//! Instagram parsing, free of any Extism call so tests run natively.
//!
//! Logged out, Instagram's API answers 429, but its web pages embed their data as
//! JSON (`<script type="application/json">` blocks):
//! - the profile page (`/{username}/`) lists the latest 12 posts with a 640px
//!   picture, the caption and, in the accessibility text, the day it was posted.
//!   A lookup needs only this page: one item per post, its link as url.
//! - a post page (`/p/{code}/`) holds the whole post: every carousel item,
//!   full-size pictures and video files. Adding an item resolves its link with it.
//!
//! With a session cookie, everything is read logged in. Logged in, the profile page
//! embeds no posts: they come from the GraphQL query Instagram's website runs for the
//! posts grid (`PolarisProfilePostsTabContentQuery_connection`), which pages with a
//! cursor. Its id and parameters are only written in the page's scripts, so they are
//! read there (`posts_query_in_script`) and kept a day.

use rs_plugin_common_interfaces::{
    RsFileType, RsLink, RsLinkType, RsRequest, RsRequestFiles, RsRequestStatus,
};
use serde_json::Value;

/// Instagram's own web app id, sent by its website on every API call.
pub const APP_ID: &str = "936619743392459";
pub const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
/// Posts asked per page of the posts query.
pub const PAGE_SIZE: u32 = 12;
/// The GraphQL query of a profile's posts grid.
pub const POSTS_QUERY: &str = "PolarisProfilePostsTabContentQuery_connection";
/// The field of its answer holding the posts.
pub const POSTS_FIELD: &str = "xdt_api__v1__feed__user_timeline_graphql_connection";
pub const GRAPHQL_URL: &str = "https://www.instagram.com/graphql/query";

pub fn profile_page_url(username: &str) -> String {
    format!("https://www.instagram.com/{}/", username)
}

pub fn post_page_url(code: &str) -> String {
    format!("https://www.instagram.com/p/{}/", code)
}

/// The post code of an Instagram post or reel link.
pub fn post_code(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("https://www.instagram.com/")
        .or_else(|| url.strip_prefix("https://instagram.com/"))?;
    let mut parts = rest.split(['/', '?', '#']).filter(|p| !p.is_empty());
    let kind = parts.next()?;
    if !matches!(kind, "p" | "reel" | "reels" | "tv") {
        return None;
    }
    let code = parts.next()?;
    code.chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        .then(|| code.to_string())
}

/// The Instagram username of a person, from its links.
pub fn username_from_socials(socials: Option<&[RsLink]>) -> Option<String> {
    socials?
        .iter()
        .filter(|link| link.platform.eq_ignore_ascii_case("instagram"))
        .filter(|link| link.kind != Some(RsLinkType::Post))
        .find_map(|link| {
            clean_username(&link.id).or_else(|| link.user.as_deref().and_then(clean_username))
        })
}

fn clean_username(value: &str) -> Option<String> {
    let name = value.trim().trim_start_matches('@').trim_matches('/');
    let valid = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_');
    valid.then(|| name.to_string())
}

/// The `Cookie` header for the session the user gave: either the whole cookie
/// string copied from a browser, or the bare `sessionid` value.
pub fn cookie_header(credential: &str) -> Option<String> {
    let credential = credential.trim();
    if credential.is_empty() {
        None
    } else if credential.contains('=') {
        Some(credential.to_string())
    } else {
        Some(format!("sessionid={}", credential))
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Photo,
    Video,
    Carousel,
}

/// A post as listed on a profile page or in the feed.
#[derive(Debug, Clone, PartialEq)]
pub struct Listed {
    pub code: String,
    pub kind: Kind,
    pub caption: Option<String>,
    /// Milliseconds since the epoch.
    pub created: Option<i64>,
    pub thumbnail: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    pub posts: Vec<Listed>,
}

/// One photo or video of a post.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub url: String,
    pub thumbnail: Option<String>,
    pub is_video: bool,
}

/// A post read from its own page or the feed: every file, full size.
#[derive(Debug, Clone, PartialEq)]
pub struct Post {
    pub code: String,
    /// Milliseconds since the epoch.
    pub created: Option<i64>,
    pub caption: Option<String>,
    pub items: Vec<Item>,
}

// region: embedded JSON

/// The JSON blocks a page embeds (`<script type="application/json">`).
fn json_blocks(html: &str) -> Vec<Value> {
    let mut blocks = vec![];
    let mut rest = html;
    while let Some(start) = rest.find("<script type=\"application/json\"") {
        rest = &rest[start..];
        let Some(open) = rest.find('>') else { break };
        let body = &rest[open + 1..];
        let Some(close) = body.find("</script>") else { break };
        if let Ok(value) = serde_json::from_str::<Value>(&body[..close]) {
            blocks.push(value);
        }
        rest = &body[close..];
    }
    blocks
}

/// The first value under `key`, anywhere in `value`.
fn find_key<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    match value {
        Value::Object(map) => map
            .get(key)
            .or_else(|| map.values().find_map(|v| find_key(v, key))),
        Value::Array(items) => items.iter().find_map(|v| find_key(v, key)),
        _ => None,
    }
}

/// The first object matching `test`, anywhere in `value`.
fn find_object<'a>(value: &'a Value, test: &dyn Fn(&Value) -> bool) -> Option<&'a Value> {
    match value {
        Value::Object(map) => {
            if test(value) {
                Some(value)
            } else {
                map.values().find_map(|v| find_object(v, test))
            }
        }
        Value::Array(items) => items.iter().find_map(|v| find_object(v, test)),
        _ => None,
    }
}

fn str_of(value: &Value, key: &str) -> Option<String> {
    match value.get(key)? {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn caption_of(media: &Value) -> Option<String> {
    media
        .get("caption")
        .and_then(|c| c.get("text"))
        .and_then(Value::as_str)
        .filter(|t| !t.trim().is_empty())
        .map(str::to_string)
}

fn kind_of(media: &Value) -> Kind {
    let typename = media.get("__typename").and_then(Value::as_str).unwrap_or_default();
    match media.get("media_type").and_then(Value::as_u64) {
        Some(8) => Kind::Carousel,
        Some(2) => Kind::Video,
        Some(_) => Kind::Photo,
        None if typename.contains("Carousel") || typename.contains("Sidecar") => Kind::Carousel,
        None if typename.contains("Video") => Kind::Video,
        None => Kind::Photo,
    }
}

// endregion: embedded JSON

// region: dates

/// The day in an accessibility text such as "Photo by NASA on December 07, 2026.",
/// as milliseconds since the epoch (midnight UTC).
pub fn day_from_accessibility(text: &str) -> Option<i64> {
    const MONTHS: [&str; 12] = [
        "January", "February", "March", "April", "May", "June", "July", "August",
        "September", "October", "November", "December",
    ];
    let mut rest = text;
    while let Some(at) = rest.find(" on ") {
        rest = &rest[at + 4..];
        let mut words = rest.split_whitespace();
        let (Some(month), Some(day), Some(year)) = (words.next(), words.next(), words.next())
        else {
            continue;
        };
        let Some(month) = MONTHS.iter().position(|m| *m == month) else {
            continue;
        };
        let day: u32 = day.trim_end_matches(',').parse().ok()?;
        let year: i64 = year
            .trim_end_matches(|c: char| !c.is_ascii_digit())
            .parse()
            .ok()?;
        if !(1..=31).contains(&day) {
            return None;
        }
        return Some(days_from_civil(year, month as u32 + 1, day) * 86_400_000);
    }
    None
}

/// Days since 1970-01-01 of a date (Howard Hinnant's algorithm).
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month = month as i64;
    let day_of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day as i64 - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

// endregion: dates

// region: profile page

/// Reads a profile page logged out: the latest posts. `None` when the page holds
/// no profile (unknown or private account, or a login wall). Logged in, the page
/// holds no posts: see `parse_posts_answer`.
pub fn parse_profile_page(html: &str) -> Option<Profile> {
    json_blocks(html).iter().find_map(|block| {
        let user = find_key(block, "xig_user_by_username")?;
        let edges = user
            .get("polaris_ordered_timeline_connection")?
            .get("edges")?
            .as_array()?;
        Some(Profile {
            posts: listed_of_edges(edges),
        })
    })
}

/// The posts of a connection's edges, one per post. The profile page and the posts
/// query give the same nodes, the query without `display_uri`.
fn listed_of_edges(edges: &[Value]) -> Vec<Listed> {
    edges
        .iter()
        .filter_map(|edge| {
            let node = edge.get("node")?;
            Some(Listed {
                code: str_of(node, "code")?,
                kind: kind_of(node),
                caption: caption_of(node),
                created: node
                    .get("taken_at")
                    .and_then(Value::as_i64)
                    .map(|s| s * 1000)
                    .or_else(|| {
                        node.get("accessibility_caption")
                            .and_then(Value::as_str)
                            .and_then(day_from_accessibility)
                    }),
                thumbnail: str_of(node, "display_uri")
                    .or_else(|| thumbnail_of(&pictures(node))),
            })
        })
        .collect()
}

// endregion: profile page

// region: post page

/// Picture urls of a media, largest first (Instagram lists the original first).
fn pictures(media: &Value) -> Vec<String> {
    let Some(candidates) = media
        .get("image_versions2")
        .and_then(|v| v.get("candidates"))
        .and_then(Value::as_array)
    else {
        return vec![];
    };
    let mut sized: Vec<(u64, String)> = candidates
        .iter()
        .filter_map(|c| {
            let url = c.get("url")?.as_str()?.to_string();
            Some((c.get("width").and_then(Value::as_u64).unwrap_or(0), url))
        })
        .collect();
    // Widths, when given, order them; otherwise keep Instagram's order.
    if sized.iter().any(|(w, _)| *w > 0) {
        sized.sort_by(|a, b| b.0.cmp(&a.0));
    }
    sized.into_iter().map(|(_, url)| url).collect()
}

/// A light thumbnail: the 320px variant when there is one.
fn thumbnail_of(pictures: &[String]) -> Option<String> {
    pictures
        .iter()
        .find(|url| url.contains("320x320"))
        .or_else(|| pictures.first())
        .cloned()
}

fn item_of(media: &Value) -> Option<Item> {
    let pictures = pictures(media);
    let thumbnail = thumbnail_of(&pictures);
    if kind_of(media) == Kind::Video {
        let video = media
            .get("video_versions")
            .and_then(Value::as_array)
            .and_then(|versions| {
                // The widest when widths are given, else Instagram's first.
                versions
                    .iter()
                    .max_by_key(|v| v.get("width").and_then(Value::as_u64).unwrap_or(0))
                    .filter(|_| versions.iter().any(|v| v.get("width").is_some()))
                    .or_else(|| versions.first())
            })
            .and_then(|v| v.get("url"))
            .and_then(Value::as_str)?;
        Some(Item {
            url: video.to_string(),
            thumbnail,
            is_video: true,
        })
    } else {
        Some(Item {
            url: pictures.first()?.clone(),
            thumbnail,
            is_video: false,
        })
    }
}

fn post_of(media: &Value, code: String) -> Option<Post> {
    let children = media
        .get("carousel_media")
        .and_then(Value::as_array)
        .filter(|c| !c.is_empty());
    let items: Vec<Item> = match children {
        Some(children) => children.iter().filter_map(item_of).collect(),
        None => item_of(media).into_iter().collect(),
    };
    (!items.is_empty()).then(|| Post {
        code,
        created: media
            .get("taken_at")
            .and_then(Value::as_i64)
            .map(|s| s * 1000),
        caption: caption_of(media),
        items,
    })
}

/// Reads a post page: the post with this code, fully.
pub fn parse_post_page(html: &str, code: &str) -> Option<Post> {
    json_blocks(html).iter().find_map(|block| {
        let media = find_object(block, &|v| {
            v.get("code").and_then(Value::as_str) == Some(code)
                && (v.get("image_versions2").is_some() || v.get("carousel_media").is_some())
        })?;
        post_of(media, code.to_string())
    })
}

// endregion: post page

// region: posts query (logged in)

/// What a logged-in page gives to run a query: the CSRF token (also sent as the
/// `csrftoken` cookie), and the `lsd` and `fb_dtsg` tokens of the form.
#[derive(Debug, Clone, PartialEq)]
pub struct PageTokens {
    pub csrf: String,
    pub lsd: String,
    pub dtsg: String,
}

/// The text between `prefix` and the next `"`.
fn quoted_after(html: &str, prefix: &str) -> Option<String> {
    let start = html.find(prefix)? + prefix.len();
    let end = html[start..].find('"')?;
    let value = &html[start..start + end];
    (!value.is_empty()).then(|| value.to_string())
}

pub fn page_tokens(html: &str) -> Option<PageTokens> {
    Some(PageTokens {
        csrf: quoted_after(html, "\"csrf_token\":\"")?,
        lsd: quoted_after(html, "\"LSD\",[],{\"token\":\"")?,
        dtsg: quoted_after(html, "\"DTSGInitialData\",[],{\"token\":\"")?,
    })
}

/// A page Instagram served logged out: the session cookie wasn't accepted.
pub fn is_logged_out_page(html: &str) -> bool {
    html.contains("\"is_logged_out_user\":true")
}

/// The scripts a page loads, in order: the posts query's id and parameters are in one.
pub fn script_urls(html: &str) -> Vec<String> {
    const PREFIX: &str = "href=\"https://static.cdninstagram.com/rsrc.php/";
    let mut urls: Vec<String> = vec![];
    let mut rest = html;
    while let Some(start) = rest.find(PREFIX) {
        rest = &rest[start + "href=\"".len()..];
        let Some(end) = rest.find('"') else { break };
        let url = rest[..end].replace("&amp;", "&");
        rest = &rest[end..];
        if url.ends_with(".js") && !urls.contains(&url) {
            urls.push(url);
        }
    }
    urls
}

/// The posts query as Instagram's scripts define it: its id, and the names of the
/// `relayprovider` flags its variables must carry.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PostsQuery {
    pub doc_id: Option<String>,
    pub providers: Option<Vec<String>>,
}

impl PostsQuery {
    pub fn is_complete(&self) -> bool {
        self.doc_id.is_some() && self.providers.is_some()
    }

    /// Adds what a script defines of the query (`__d("…_instagramRelayOperation"`
    /// exports its id, `__d("….graphql"` or `__d("…$Parameters"` lists its modules).
    pub fn read_script(&mut self, js: &str) {
        if self.doc_id.is_none() {
            let module = format!("__d(\"{}_instagramRelayOperation\",[],(function(", POSTS_QUERY);
            if let Some(start) = js.find(&module) {
                let body = &js[start..];
                // The module is one line: its exports are before the next line.
                let body = &body[..body.find('\n').unwrap_or(body.len())];
                self.doc_id = quoted_after(body, "exports=\"");
            }
        }
        if self.providers.is_none() {
            for suffix in [".graphql", "$Parameters"] {
                let module = format!("__d(\"{}{}\",[", POSTS_QUERY, suffix);
                let Some(start) = js.find(&module) else { continue };
                let list = &js[start + module.len()..];
                let Some(end) = list.find(']') else { continue };
                let mut providers: Vec<String> = vec![];
                for name in list[..end].split(',') {
                    let name = name.trim().trim_matches('"');
                    if let Some(name) = name.strip_suffix(".relayprovider") {
                        if !providers.iter().any(|p| p == name) {
                            providers.push(name.to_string());
                        }
                    }
                }
                // A module listing none (`.graphql` often lists nothing) isn't the list.
                if !providers.is_empty() {
                    self.providers = Some(providers);
                    break;
                }
            }
        }
    }
}

fn form_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(byte as char),
            _ => out.push_str(&format!("%{:02X}", byte)),
        }
    }
    out
}

/// The form of a posts query: a page of `username`'s posts, after `cursor`.
pub fn posts_query_body(
    doc_id: &str,
    providers: &[String],
    tokens: &PageTokens,
    username: &str,
    cursor: Option<&str>,
) -> String {
    let mut variables = serde_json::json!({
        "after": cursor,
        "before": null,
        "data": { "count": PAGE_SIZE },
        "first": PAGE_SIZE,
        "last": null,
        "username": username,
    });
    for name in providers {
        // Instagram's own page sets every flag but the crawler one.
        variables[format!("__relay_internal__pv__{}relayprovider", name)] =
            Value::Bool(name != "PolarisSEOIsCrawler");
    }
    [
        ("fb_dtsg", tokens.dtsg.as_str()),
        ("lsd", tokens.lsd.as_str()),
        ("fb_api_caller_class", "RelayModern"),
        ("fb_api_req_friendly_name", POSTS_QUERY),
        ("server_timestamps", "true"),
        ("variables", &variables.to_string()),
        ("doc_id", doc_id),
    ]
    .iter()
    .map(|(k, v)| format!("{}={}", k, form_encode(v)))
    .collect::<Vec<_>>()
    .join("&")
}

/// A page of the posts query: one item per post, and the cursor of the next page.
/// An error answer gives its message.
pub fn parse_posts_answer(json: &str) -> Result<(Vec<Listed>, Option<String>), String> {
    let answer: Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    // An error may come with `data` whose field is null: that's no page either.
    let Some(connection) = answer
        .get("data")
        .and_then(|d| d.get(POSTS_FIELD))
        .filter(|c| c.is_object())
    else {
        let message = answer
            .get("errors")
            .and_then(|e| e.get(0))
            .and_then(|e| e.get("message"))
            .and_then(Value::as_str)
            .unwrap_or("no posts in the answer");
        return Err(message.to_string());
    };
    let posts = connection
        .get("edges")
        .and_then(Value::as_array)
        .map(|edges| listed_of_edges(edges))
        .unwrap_or_default();
    let info = connection.get("page_info");
    let more = info.and_then(|i| i.get("has_next_page")).and_then(Value::as_bool) == Some(true);
    let next = info.and_then(|i| str_of(i, "end_cursor")).filter(|_| more);
    Ok((posts, next))
}

// endregion: posts query

// region: requests

fn extension(is_video: bool) -> &'static str {
    if is_video {
        "mp4"
    } else {
        "jpg"
    }
}

fn mime(is_video: bool) -> String {
    if is_video { "video/mp4" } else { "image/jpeg" }.to_string()
}

fn file_kind(is_video: bool) -> RsFileType {
    if is_video {
        RsFileType::Video
    } else {
        RsFileType::Photo
    }
}

/// The name of a post's file: `{user}_{code}.jpg`, or `{user}_{code}_{n}.jpg` in a carousel.
fn file_name(username: &str, code: &str, index: Option<usize>, is_video: bool) -> String {
    match index {
        Some(index) => format!("{}_{}_{}.{}", username, code, index + 1, extension(is_video)),
        None => format!("{}_{}.{}", username, code, extension(is_video)),
    }
}

/// A short title from a caption: its first line, at most 80 characters.
fn title_of(caption: &str) -> String {
    let line = caption
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or_default();
    let mut title: String = line.chars().take(80).collect();
    if line.chars().count() > 80 {
        title.push('…');
    }
    title
}

/// What every request of a post shares: its link (the origin, so adding the same
/// file twice is caught as a duplicate), date and caption.
fn post_request(code: &str, created: Option<i64>, caption: Option<&str>) -> RsRequest {
    RsRequest {
        origin_url: Some(post_page_url(code)),
        created,
        title: caption.map(title_of),
        description: caption.map(str::to_string),
        ..Default::default()
    }
}

/// The lookup's items: one per listed post, its link as url. Adding one asks
/// request plugins to resolve the link, which this plugin does from the post page.
pub fn listed_requests(username: &str, posts: &[Listed]) -> Vec<RsRequest> {
    posts
        .iter()
        .map(|post| {
            let single = match post.kind {
                Kind::Photo => Some(false),
                Kind::Video => Some(true),
                Kind::Carousel => None,
            };
            RsRequest {
                url: post_page_url(&post.code),
                status: RsRequestStatus::Unprocessed,
                // The post's link stays valid: it can be kept and resolved later.
                permanent: true,
                thumbnail: thumbnail(post.thumbnail.as_deref()),
                filename: single.map(|v| file_name(username, &post.code, None, v)),
                mime: single.map(mime),
                kind: Some(single.map(file_kind).unwrap_or(RsFileType::Album)),
                ..post_request(&post.code, post.created, post.caption.as_deref())
            }
        })
        .collect()
}

/// A picture's thumbnail: Instagram's files load without headers.
fn thumbnail(url: Option<&str>) -> Option<Box<RsRequest>> {
    url.map(|url| Box::new(RsRequest::from_url(url)))
}

/// Resolves a post link to its file. A carousel without a `selected_file` asks
/// for one: its files are named `{user}_{code}_{n}.ext`.
pub fn resolve(mut request: RsRequest, username: &str, post: &Post) -> Option<RsRequest> {
    let carousel = post.items.len() > 1;
    let index = if carousel {
        match request.selected_file.as_deref() {
            Some(selected) => post.items.iter().enumerate().position(|(i, item)| {
                file_name(username, &post.code, Some(i), item.is_video) == selected
            })?,
            None => {
                request.files = Some(
                    post.items
                        .iter()
                        .enumerate()
                        .map(|(i, item)| RsRequestFiles {
                            name: file_name(username, &post.code, Some(i), item.is_video),
                            mime: Some(mime(item.is_video)),
                            ..Default::default()
                        })
                        .collect(),
                );
                request.status = RsRequestStatus::NeedFileSelection;
                return Some(request);
            }
        }
    } else {
        0
    };
    let item = post.items.get(index)?;
    request.url = item.url.clone();
    request.status = RsRequestStatus::FinalPublic;
    // Instagram's file addresses are signed and expire.
    request.permanent = false;
    request.mime = Some(mime(item.is_video));
    request.kind = Some(file_kind(item.is_video));
    request.filename = Some(file_name(username, &post.code, carousel.then_some(index), item.is_video));
    if request.thumbnail.is_none() {
        request.thumbnail = thumbnail(item.thumbnail.as_deref());
    }
    // The post page has the exact time; the profile only the day.
    if post.created.is_some() {
        request.created = post.created;
    }
    if request.description.is_none() {
        request.description = post.caption.clone();
    }
    request.origin_url.get_or_insert_with(|| post_page_url(&post.code));
    Some(request)
}

/// The username a post page names as the post's owner.
pub fn owner_of_post_page(html: &str, code: &str) -> Option<String> {
    json_blocks(html).iter().find_map(|block| {
        let media = find_object(block, &|v| {
            v.get("code").and_then(Value::as_str) == Some(code) && v.get("user").is_some()
        })?;
        media
            .get("user")
            .and_then(|u| str_of(u, "username"))
            .or_else(|| media.get("owner").and_then(|u| str_of(u, "username")))
    })
}

// endregion: requests
