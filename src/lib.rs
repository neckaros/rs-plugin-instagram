use extism_pdk::{
    host_fn, http, log, plugin_fn, FnResult, HttpRequest, Json, LogLevel, WithReturnCode,
};
use rs_plugin_common_interfaces::{
    lookup::{RsLookupQuery, RsLookupSourceResult, RsLookupWrapper},
    request::RsRequestPluginRequest,
    CredentialType, PluginCredential, PluginInformation, PluginType, RsRequest,
};
use serde::Serialize;

pub mod instagram;

use instagram::{
    cookie_header, is_logged_out_page, listed_requests, owner_of_post_page, page_tokens,
    parse_post_page, parse_posts_answer, parse_profile_page, post_code, post_page_url,
    posts_query_body, profile_page_url, resolve, script_urls, username_from_socials, PageTokens,
    PostsQuery, APP_ID, GRAPHQL_URL, POSTS_FIELD, POSTS_QUERY, USER_AGENT,
};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CacheSet {
    key: String,
    value: String,
    ttl_seconds: u64,
}

#[host_fn]
extern "ExtismHost" {
    fn rs_cache_get(key: String) -> Json<Option<String>>;
    fn rs_cache_set(entry: Json<CacheSet>);
    fn rs_cache_remove(key: String);
}

/// The server cache key of the posts query read from Instagram's scripts.
const POSTS_QUERY_CACHE: &str = "posts-query";
/// Scripts read at most to find the posts query (it was in the second one).
const MAX_SCRIPTS: usize = 12;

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
        description: "Latest photos and videos a person posted on Instagram, from the Instagram link on the person; adding one downloads it full size. Optional credential: an Instagram session cookie (sessionid): with it everything is read logged in, and the posts page past the latest 12.".into(),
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

enum Accept<'a> {
    /// A page, asked like a browser opening it.
    Page,
    /// A script of a page.
    Script,
    /// The posts query, posted like Instagram's website does from `username`'s page.
    Query {
        tokens: &'a PageTokens,
        username: &'a str,
    },
}

fn get(url: &str, accept: Accept, cookie: Option<&str>) -> FnResult<String> {
    fetch(url, accept, cookie, None)
}

fn fetch(url: &str, accept: Accept, cookie: Option<&str>, body: Option<String>) -> FnResult<String> {
    let mut request = HttpRequest {
        url: url.to_string(),
        headers: Default::default(),
        method: Some(if body.is_some() { "POST" } else { "GET" }.into()),
    };
    let mut cookie = cookie.map(str::to_string);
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
        Accept::Script => {
            headers.insert("Accept".into(), "*/*".into());
            headers.insert("Referer".into(), "https://www.instagram.com/".into());
            headers.insert("Sec-Fetch-Dest".into(), "script".into());
            headers.insert("Sec-Fetch-Mode".into(), "no-cors".into());
            headers.insert("Sec-Fetch-Site".into(), "cross-site".into());
            // A script is public: the session stays on Instagram's own pages.
            cookie = None;
        }
        Accept::Query { tokens, username } => {
            headers.insert("Accept".into(), "*/*".into());
            headers.insert("Content-Type".into(), "application/x-www-form-urlencoded".into());
            headers.insert("X-CSRFToken".into(), tokens.csrf.clone());
            headers.insert("X-FB-LSD".into(), tokens.lsd.clone());
            headers.insert("X-FB-Friendly-Name".into(), POSTS_QUERY.into());
            headers.insert("X-Root-Field-Name".into(), POSTS_FIELD.into());
            headers.insert("X-IG-App-ID".into(), APP_ID.into());
            headers.insert("Origin".into(), "https://www.instagram.com".into());
            headers.insert("Referer".into(), profile_page_url(username));
            headers.insert("Sec-Fetch-Dest".into(), "empty".into());
            headers.insert("Sec-Fetch-Mode".into(), "cors".into());
            headers.insert("Sec-Fetch-Site".into(), "same-origin".into());
            // The page sets this cookie with the token; the query checks they match.
            cookie = cookie.map(|c| {
                if c.contains("csrftoken=") {
                    c
                } else {
                    format!("{}; csrftoken={}", c, tokens.csrf)
                }
            });
        }
    }
    let had_cookie = cookie.is_some();
    if let Some(cookie) = cookie {
        headers.insert("Cookie".into(), cookie);
    }

    let response = http::request::<Vec<u8>>(&request, body.map(String::into_bytes))?;
    let status = response.status_code();
    let body = String::from_utf8_lossy(&response.body()).to_string();
    match status {
        200..=299 => Ok(body),
        401 | 403 => Err(error(
            format!(
                "Instagram refused the request (HTTP {}): {}",
                status,
                if had_cookie {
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

/// A person's latest posts: one item per post, its url the post's link, resolved by
/// `process` when it is added. Logged out, the profile page lists the latest 12 and
/// there is no next page. With a session cookie every page is read logged in, from
/// the posts query; the page key is its cursor.
#[plugin_fn]
pub fn lookup(Json(lookup): Json<RsLookupWrapper>) -> FnResult<Json<PaginatedLookupSourceResult>> {
    let RsLookupQuery::Person(person) = lookup.query else {
        return Ok(not_applicable());
    };
    let Some(username) = username_from_socials(person.socials.as_deref()) else {
        return Ok(not_applicable());
    };
    let cookie = cookie_of(lookup.credential);
    let cursor = person.page_key.as_deref().filter(|k| !k.is_empty());

    let Some(cookie) = cookie.as_deref() else {
        if cursor.is_some() {
            return Err(error("Paging past the latest posts needs an Instagram session cookie", 401));
        }
        let page = get(&profile_page_url(&username), Accept::Page, None)?;
        let posts = parse_profile_page(&page).map(|p| p.posts).unwrap_or_default();
        return Ok(found(listed_requests(&username, &posts), None));
    };

    let page = get(&profile_page_url(&username), Accept::Page, Some(cookie))?;
    if is_logged_out_page(&page) {
        return Err(error(
            "Instagram didn't accept the session cookie: it may have expired",
            401,
        ));
    }
    let Some(tokens) = page_tokens(&page) else {
        return Err(error("The Instagram page has no form tokens: its layout changed", 500));
    };
    let (doc_id, providers) = posts_query(&page)?;
    let body = posts_query_body(&doc_id, &providers, &tokens, &username, cursor);
    let answer = fetch(
        GRAPHQL_URL,
        Accept::Query {
            tokens: &tokens,
            username: &username,
        },
        Some(cookie),
        Some(body),
    )?;
    let (posts, next) = parse_posts_answer(&answer).map_err(|message| {
        // A changed query is read again from the scripts next time.
        let _ = unsafe { rs_cache_remove(POSTS_QUERY_CACHE.to_string()) };
        error(format!("Instagram's posts query failed: {}", message), 500)
    })?;
    Ok(found(listed_requests(&username, &posts), next))
}

/// The posts query's id and flags: from the server cache, else from the page's
/// scripts (read in order, until both are found), then kept a day.
fn posts_query(page: &str) -> FnResult<(String, Vec<String>)> {
    if let Ok(Json(Some(cached))) = unsafe { rs_cache_get(POSTS_QUERY_CACHE.to_string()) } {
        if let Ok(PostsQuery {
            doc_id: Some(doc_id),
            providers: Some(providers),
        }) = serde_json::from_str(&cached)
        {
            return Ok((doc_id, providers));
        }
    }
    let mut query = PostsQuery::default();
    for url in script_urls(page).iter().take(MAX_SCRIPTS) {
        query.read_script(&get(url, Accept::Script, None)?);
        if query.is_complete() {
            break;
        }
    }
    let Ok(value) = serde_json::to_string(&query) else {
        return Err(error("The posts query can't be kept", 500));
    };
    let PostsQuery {
        doc_id: Some(doc_id),
        providers: Some(providers),
    } = query
    else {
        return Err(error("Instagram's scripts no longer define its posts query", 500));
    };
    let _ = unsafe {
        rs_cache_set(Json(CacheSet {
            key: POSTS_QUERY_CACHE.to_string(),
            value,
            ttl_seconds: 86_400,
        }))
    };
    Ok((doc_id, providers))
}

fn not_applicable() -> Json<PaginatedLookupSourceResult> {
    Json(PaginatedLookupSourceResult {
        result: RsLookupSourceResult::NotApplicable,
        next_page_key: None,
    })
}

/// Resolves an Instagram post link to its photo or video, full size, from the
/// post page (logged in with a session cookie). A carousel asks which file
/// (`selectedFile`) when none is chosen.
#[plugin_fn]
pub fn process(Json(input): Json<RsRequestPluginRequest>) -> FnResult<Json<RsRequest>> {
    let Some(code) = post_code(&input.request.url) else {
        return Err(error("Not an Instagram post", 404));
    };
    let cookie = cookie_of(input.credential);
    let page = get(&post_page_url(&code), Accept::Page, cookie.as_deref())?;
    let Some(post) = parse_post_page(&page, &code) else {
        return Err(error(
            "The Instagram post page holds no post: it may be private or removed",
            404,
        ));
    };
    // Files are named after the owner; a link alone doesn't say who.
    let username = owner_of_post_page(&page, &code).unwrap_or_else(|| "instagram".to_string());
    resolve(input.request, &username, &post)
        .map(Json)
        .ok_or_else(|| error("The selected file is not in this Instagram post", 404))
}
