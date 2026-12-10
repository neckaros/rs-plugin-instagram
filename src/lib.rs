use extism_pdk::{http, log, plugin_fn, FnResult, HttpRequest, Json, LogLevel, WithReturnCode};
use rs_plugin_common_interfaces::{
    lookup::{RsLookupQuery, RsLookupSourceResult, RsLookupWrapper},
    request::RsRequestPluginRequest,
    CredentialType, PluginCredential, PluginInformation, PluginType, RsRequest,
};
use serde::Serialize;

pub mod instagram;

use instagram::{
    cookie_header, feed_url, listed_requests, max_id_after, owner_of_post_page, page_key,
    parse_feed, parse_page_key, parse_post_page, parse_profile_page, post_code, post_page_url,
    post_requests, profile_page_url, resolve, username_from_socials, APP_ID, USER_AGENT,
};

/// The version Redseat shows for the plugin: the minor of the crate version
/// (0.N.0 is version N), so a release can't report an older number.
const PLUGIN_VERSION: u16 = parse_version(env!("CARGO_PKG_VERSION_MINOR"));

const fn parse_version(digits: &str) -> u16 {
    let bytes = digits.as_bytes();
    let mut value = 0u16;
    let mut i = 0;
    while i < bytes.len() {
        value = value * 10 + (bytes[i] - b'0') as u16;
        i += 1;
    }
    value
}

/// A lookup answer with the key of the next page, which the server reads.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PaginatedLookupSourceResult {
    result: RsLookupSourceResult,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_page_key: Option<String>,
}

#[plugin_fn]
pub fn infos() -> FnResult<Json<PluginInformation>> {
    Ok(Json(PluginInformation {
        name: "instagram".into(),
        capabilities: vec![PluginType::Lookup, PluginType::Request],
        version: PLUGIN_VERSION,
        interface_version: 1,
        repo: Some("https://github.com/neckaros/rs-plugin-instagram".to_string()),
        publisher: "neckaros".into(),
        description: "Latest photos and videos a person posted on Instagram, from the Instagram link on the person; adding one downloads it full size. Optional credential: an Instagram session cookie (sessionid), to page past the latest 12 posts.".into(),
        credential_kind: Some(CredentialType::Token),
        ..Default::default()
    }))
}

fn error(message: impl Into<String>, code: i32) -> WithReturnCode<extism_pdk::Error> {
    WithReturnCode::new(extism_pdk::Error::msg(message.into()), code)
}

fn cookie_of(credential: Option<PluginCredential>) -> Option<String> {
    credential
        .and_then(|c| c.password)
        .and_then(|p| cookie_header(&p))
}

enum Accept {
    /// A page, asked like a browser opening it.
    Page,
    /// The API, asked like Instagram's website does.
    Api,
}

fn get(url: &str, accept: Accept, cookie: Option<&str>) -> FnResult<String> {
    let mut request = HttpRequest {
        url: url.to_string(),
        headers: Default::default(),
        method: Some("GET".into()),
    };
    let headers = &mut request.headers;
    headers.insert("User-Agent".into(), USER_AGENT.into());
    headers.insert("Accept-Language".into(), "en-US,en;q=0.9".into());
    headers.insert(
        "sec-ch-ua".into(),
        "\"Chromium\";v=\"131\", \"Not_A Brand\";v=\"24\"".into(),
    );
    headers.insert("sec-ch-ua-mobile".into(), "?0".into());
    headers.insert("sec-ch-ua-platform".into(), "\"Windows\"".into());
    match accept {
        Accept::Page => {
            headers.insert(
                "Accept".into(),
                "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8".into(),
            );
            headers.insert("Sec-Fetch-Dest".into(), "document".into());
            headers.insert("Sec-Fetch-Mode".into(), "navigate".into());
            headers.insert("Sec-Fetch-Site".into(), "none".into());
            headers.insert("Sec-Fetch-User".into(), "?1".into());
            headers.insert("Upgrade-Insecure-Requests".into(), "1".into());
        }
        Accept::Api => {
            headers.insert("Accept".into(), "*/*".into());
            headers.insert("X-IG-App-ID".into(), APP_ID.into());
            headers.insert("X-Requested-With".into(), "XMLHttpRequest".into());
            headers.insert("Referer".into(), "https://www.instagram.com/".into());
            headers.insert("Sec-Fetch-Dest".into(), "empty".into());
            headers.insert("Sec-Fetch-Mode".into(), "cors".into());
            headers.insert("Sec-Fetch-Site".into(), "same-origin".into());
        }
    }
    if let Some(cookie) = cookie {
        headers.insert("Cookie".into(), cookie.into());
    }

    let response = http::request::<Vec<u8>>(&request, None)?;
    let status = response.status_code();
    let body = String::from_utf8_lossy(&response.body()).to_string();
    match status {
        200..=299 => Ok(body),
        401 | 403 => Err(error(
            format!(
                "Instagram refused the request (HTTP {}): {}",
                status,
                if cookie.is_some() {
                    "the session cookie may have expired"
                } else {
                    "set an Instagram session cookie as the plugin's credential"
                }
            ),
            status as i32,
        )),
        404 => Err(error("Instagram has no such page", 404)),
        429 => Err(error(
            "Instagram is rate limiting this server (HTTP 429); try again later",
            429,
        )),
        _ => {
            log!(
                LogLevel::Error,
                "Instagram HTTP {}: {}",
                status,
                body.chars().take(300).collect::<String>()
            );
            Err(error(format!("Instagram answered HTTP {}", status), status as i32))
        }
    }
}

fn found(requests: Vec<RsRequest>, next_page_key: Option<String>) -> Json<PaginatedLookupSourceResult> {
    Json(PaginatedLookupSourceResult {
        result: if requests.is_empty() {
            RsLookupSourceResult::NotFound
        } else {
            RsLookupSourceResult::Requests(requests)
        },
        next_page_key,
    })
}

/// A person's latest posts: one item per post, from the profile page alone. Each
/// item's url is the post's link, resolved by `process` when it is added. With a
/// session cookie, the next pages come from the feed API, full size already.
#[plugin_fn]
pub fn lookup(Json(lookup): Json<RsLookupWrapper>) -> FnResult<Json<PaginatedLookupSourceResult>> {
    let RsLookupQuery::Person(person) = lookup.query else {
        return Ok(not_applicable());
    };
    let Some(username) = username_from_socials(person.socials.as_deref()) else {
        return Ok(not_applicable());
    };
    let cookie = cookie_of(lookup.credential);

    if let Some((user_pk, max_id)) = person.page_key.as_deref().and_then(parse_page_key) {
        let Some(cookie) = cookie.as_deref() else {
            return Err(error("Paging past the latest posts needs an Instagram session cookie", 401));
        };
        let feed = get(&feed_url(&user_pk, Some(&max_id)), Accept::Api, Some(cookie))?;
        let (posts, next_max_id) = parse_feed(&feed)
            .map_err(|e| error(format!("Unexpected Instagram feed answer: {}", e), 500))?;
        let next = next_max_id.map(|max_id| page_key(&user_pk, &max_id));
        return Ok(found(post_requests(&username, &posts), next));
    }

    let page = get(&profile_page_url(&username), Accept::Page, cookie.as_deref())?;
    let Some(profile) = parse_profile_page(&page) else {
        return Ok(found(vec![], None));
    };
    // Only a session can page further, from the last post listed.
    let last_pk = profile.posts.last().and_then(|post| post.pk.as_deref());
    let next = match (&cookie, &profile.user_pk, last_pk) {
        (Some(_), Some(user_pk), Some(last_pk)) if profile.posts.len() >= 12 => {
            Some(page_key(user_pk, &max_id_after(last_pk, user_pk)))
        }
        _ => None,
    };
    Ok(found(listed_requests(&username, &profile.posts), next))
}

fn not_applicable() -> Json<PaginatedLookupSourceResult> {
    Json(PaginatedLookupSourceResult {
        result: RsLookupSourceResult::NotApplicable,
        next_page_key: None,
    })
}

/// Resolves an Instagram post link to its photo or video, full size, from the
/// post page. A carousel asks which file (`selectedFile`) when none is chosen.
#[plugin_fn]
pub fn process(Json(input): Json<RsRequestPluginRequest>) -> FnResult<Json<RsRequest>> {
    let Some(code) = post_code(&input.request.url) else {
        return Err(error("Not an Instagram post", 404));
    };
    let cookie = cookie_of(input.credential);
    let page = get(&post_page_url(&code), Accept::Page, cookie.as_deref())?;
    let Some(post) = parse_post_page(&page, &code) else {
        return Err(error(
            if cookie.is_some() {
                "The Instagram post page holds no post: it may be private or removed"
            } else {
                "The Instagram post page holds no post: it may be private or removed, or need a session cookie"
            },
            404,
        ));
    };
    // Files are named after the owner; a link alone doesn't say who.
    let username = owner_of_post_page(&page, &code).unwrap_or_else(|| "instagram".to_string());
    resolve(input.request, &username, &post)
        .map(Json)
        .ok_or_else(|| error("The selected file is not in this Instagram post", 404))
}
