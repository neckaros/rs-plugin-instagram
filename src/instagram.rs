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
//! With a session cookie, the user feed API (`/api/v1/feed/user/{pk}/`) pages
//! further back, with full-size files directly.

use rs_plugin_common_interfaces::{
    RsFileType, RsLink, RsLinkType, RsRequest, RsRequestFiles, RsRequestStatus,
};
use serde_json::Value;

/// Instagram's own web app id, sent by its website on every API call.
pub const APP_ID: &str = "936619743392459";
pub const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
/// Posts asked per feed page.
pub const PAGE_SIZE: u32 = 12;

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

pub fn feed_url(user_pk: &str, max_id: Option<&str>) -> String {
    let mut url = format!(
        "https://www.instagram.com/api/v1/feed/user/{}/?count={}",
        user_pk, PAGE_SIZE
    );
    if let Some(max_id) = max_id {
        url.push_str("&max_id=");
        url.push_str(max_id);
    }
    url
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

/// A feed page key: the user's pk and the feed's `max_id`.
pub fn page_key(user_pk: &str, max_id: &str) -> String {
    format!("{}:{}", user_pk, max_id)
}

pub fn parse_page_key(key: &str) -> Option<(String, String)> {
    let (user_pk, max_id) = key.split_once(':')?;
    (!user_pk.is_empty() && !max_id.is_empty())
        .then(|| (user_pk.to_string(), max_id.to_string()))
}

/// The feed position after a post: Instagram media ids are `{post pk}_{user pk}`.
pub fn max_id_after(post_pk: &str, user_pk: &str) -> String {
    format!("{}_{}", post_pk, user_pk)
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
    pub pk: Option<String>,
    pub code: String,
    pub kind: Kind,
    pub caption: Option<String>,
    /// Milliseconds since the epoch.
    pub created: Option<i64>,
    pub thumbnail: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    pub user_pk: Option<String>,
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

/// Reads a profile page: the user's pk and latest posts. `None` when the page
/// holds no profile (unknown or private account, or a login wall).
pub fn parse_profile_page(html: &str) -> Option<Profile> {
    json_blocks(html).iter().find_map(|block| {
        let user = find_key(block, "xig_user_by_username")?;
        let edges = user
            .get("polaris_ordered_timeline_connection")?
            .get("edges")?
            .as_array()?;
        let posts = edges
            .iter()
            .filter_map(|edge| {
                let node = edge.get("node")?;
                Some(Listed {
                    pk: str_of(node, "pk"),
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
                    thumbnail: str_of(node, "display_uri"),
                })
            })
            .collect();
        Some(Profile {
            user_pk: str_of(user, "pk"),
            posts,
        })
    })
}

// endregion: profile page

// region: post page and feed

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

/// A feed page: its posts, full size, and the feed position of the next page.
pub fn parse_feed(json: &str) -> Result<(Vec<Post>, Option<String>), serde_json::Error> {
    let answer: Value = serde_json::from_str(json)?;
    let posts = answer
        .get("items")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|post| post_of(post, str_of(post, "code")?))
                .collect()
        })
        .unwrap_or_default();
    let more = answer.get("more_available").and_then(Value::as_bool) == Some(true);
    let next_max_id = str_of(&answer, "next_max_id").filter(|_| more);
    Ok((posts, next_max_id))
}

// endregion: post page and feed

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

/// The feed's items: one per photo or video, ready to download.
pub fn post_requests(username: &str, posts: &[Post]) -> Vec<RsRequest> {
    posts
        .iter()
        .flat_map(|post| {
            let carousel = post.items.len() > 1;
            post.items.iter().enumerate().map(move |(index, item)| RsRequest {
                url: item.url.clone(),
                status: RsRequestStatus::FinalPublic,
                thumbnail: thumbnail(item.thumbnail.as_deref()),
                filename: Some(file_name(username, &post.code, carousel.then_some(index), item.is_video)),
                mime: Some(mime(item.is_video)),
                kind: Some(file_kind(item.is_video)),
                ..post_request(&post.code, post.created, post.caption.as_deref())
            })
        })
        .collect()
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
