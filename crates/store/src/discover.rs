//! Finding games beyond the featured lists: Steam store search (by name,
//! genre tags, price and sort order) and recommendations from the genres the
//! user plays most.
//!
//! All anonymous and read-only, from the public endpoints the Steam store's
//! own pages use:
//!
//! * `store.steampowered.com/search/results/?json=1` gives matching app ids
//!   (names and tiny logos only);
//! * `IStoreBrowseService/GetItems` fills in price, reviews, tags, release
//!   date and capsule art for those ids in one request;
//! * `IStoreService/GetTagList` names the tag ids (fetched once per run).

use crate::steam::{get_json, search_appids};
use crate::{ItemDetails, Price, Review, StoreId, StoreItem, StoreLink};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

const SEARCH: &str = "https://store.steampowered.com/search/results/?json=1&category1=998&l=english";
const GET_ITEMS: &str = "https://api.steampowered.com/IStoreBrowseService/GetItems/v1/";
const TAG_LIST: &str = "https://api.steampowered.com/IStoreService/GetTagList/v1/?language=english";
const ASSET_BASE: &str = "https://shared.akamai.steamstatic.com/store_item_assets/";
/// Results per page (Steam's search returns about this many per request).
pub const PAGE: usize = 24;

/// Tags that say little about what a game is like, skipped when working out
/// someone's taste: Indie, Singleplayer, Early Access, Free to Play,
/// Multiplayer, Great Soundtrack, Atmospheric, 2D, 3D.
const GENERIC_TAGS: [u32; 9] = [492, 4182, 493, 113, 3859, 1756, 4166, 3871, 4191];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscoverSort {
    /// Best match for a search term (top sellers without one).
    #[default]
    Relevance,
    TopSellers,
    Newest,
    PriceLow,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PriceFilter {
    #[default]
    Any,
    /// Free to play or free to keep.
    Free,
    OnSale,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DiscoverQuery {
    #[serde(default)]
    pub term: String,
    /// Steam tag ids; a game must have all of them.
    #[serde(default)]
    pub tags: Vec<u32>,
    #[serde(default)]
    pub sort: DiscoverSort,
    #[serde(default)]
    pub price: PriceFilter,
    /// Offset into the results (from the previous page's `next`).
    #[serde(default)]
    pub start: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DiscoverPage {
    pub items: Vec<StoreItem>,
    /// Offset of the next page, when there may be more.
    pub next: Option<u32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Recommendations {
    pub items: Vec<StoreItem>,
    /// The genres the picks are based on, strongest first.
    pub tags: Vec<String>,
    /// The played games those genres came from.
    pub based_on: Vec<String>,
}

/// A game from the user's library used to work out their taste.
#[derive(Debug, Clone)]
pub struct Seed {
    pub appid: u32,
    pub title: String,
    /// Relative importance (e.g. from hours played).
    pub weight: f64,
}

/// The search URL for a query (without the region).
pub(crate) fn search_url(q: &DiscoverQuery) -> String {
    let mut url = format!("{SEARCH}&start={}&count={PAGE}", q.start);
    let term = q.term.trim();
    if !term.is_empty() {
        let encoded: String = url::form_urlencoded::byte_serialize(term.as_bytes()).collect();
        url.push_str(&format!("&term={encoded}"));
    }
    if !q.tags.is_empty() {
        let tags: Vec<String> = q.tags.iter().take(5).map(u32::to_string).collect();
        url.push_str(&format!("&tags={}", tags.join("%2C")));
    }
    match q.sort {
        DiscoverSort::Relevance if term.is_empty() => url.push_str("&filter=topsellers"),
        DiscoverSort::Relevance => {}
        DiscoverSort::TopSellers => url.push_str("&filter=topsellers"),
        DiscoverSort::Newest => url.push_str("&sort_by=Released_DESC"),
        DiscoverSort::PriceLow => url.push_str("&sort_by=Price_ASC"),
    }
    match q.price {
        PriceFilter::Any => {}
        PriceFilter::Free => url.push_str("&maxprice=free"),
        PriceFilter::OnSale => url.push_str("&specials=1"),
    }
    url
}

fn with_cc(url: String, cc: Option<&str>) -> String {
    match cc {
        Some(cc) => format!("{url}&cc={cc}"),
        None => url,
    }
}

pub(crate) async fn search(
    http: &reqwest::Client,
    tag_names: &HashMap<u32, String>,
    q: &DiscoverQuery,
    cc: Option<&str>,
) -> Result<DiscoverPage, String> {
    let body = get_json(http, &with_cc(search_url(q), cc)).await?;
    let found = search_appids(&body);
    let raw_count = body.get("items").and_then(|i| i.as_array()).map_or(0, Vec::len);
    let next = (raw_count >= PAGE).then(|| q.start + raw_count as u32);
    let ids: Vec<u32> = found.into_iter().take(PAGE).collect();
    let items = details(http, tag_names, &ids, cc, 4).await?;
    Ok(DiscoverPage { items, next })
}

/// App ids for a search, without details (for recommendations).
async fn search_ids(http: &reqwest::Client, q: &DiscoverQuery, cc: Option<&str>) -> Result<Vec<u32>, String> {
    Ok(search_appids(&get_json(http, &with_cc(search_url(q), cc)).await?))
}

/// The Steam app with exactly this title (ignoring case, symbols and a
/// leading "The"), for using games from other stores as taste seeds.
pub(crate) async fn find_appid(http: &reqwest::Client, title: &str) -> Result<Option<u32>, String> {
    let q = DiscoverQuery { term: title.to_string(), ..Default::default() };
    let body = get_json(http, &search_url(&q)).await?;
    let wanted = norm_title(title);
    let items = body.get("items").and_then(|i| i.as_array()).cloned().unwrap_or_default();
    Ok(items.iter().take(5).find_map(|item| {
        let name = item.get("name")?.as_str()?;
        let id = search_appids(&serde_json::json!({ "items": [item] })).into_iter().next()?;
        (norm_title(name) == wanted).then_some(id)
    }))
}

fn norm_title(s: &str) -> String {
    let clean: String = s
        .to_lowercase()
        .chars()
        .filter(|c| !matches!(c, '™' | '®' | '©'))
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    let joined = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    joined.strip_prefix("the ").unwrap_or(&joined).to_string()
}

pub(crate) async fn tag_names(http: &reqwest::Client) -> Result<HashMap<u32, String>, String> {
    #[derive(Deserialize)]
    struct Resp {
        response: Inner,
    }
    #[derive(Deserialize)]
    struct Inner {
        #[serde(default)]
        tags: Vec<Tag>,
    }
    #[derive(Deserialize)]
    struct Tag {
        tagid: u32,
        name: String,
    }
    let resp: Resp = serde_json::from_value(get_json(http, TAG_LIST).await?).map_err(|e| e.to_string())?;
    Ok(resp.response.tags.into_iter().map(|t| (t.tagid, t.name)).collect())
}

// ---------- GetItems ----------

#[derive(Deserialize)]
struct ItemsResp {
    response: ItemsInner,
}

#[derive(Deserialize)]
struct ItemsInner {
    #[serde(default)]
    store_items: Vec<BrowseItem>,
}

#[derive(Deserialize, Default)]
struct BrowseItem {
    appid: Option<u32>,
    name: Option<String>,
    /// 0 = game; DLC, software, music etc. are other values.
    #[serde(rename = "type")]
    kind: Option<u32>,
    #[serde(default)]
    success: u32,
    #[serde(default)]
    is_free: bool,
    #[serde(default)]
    is_coming_soon: bool,
    #[serde(default)]
    tags: Vec<WeightedTag>,
    reviews: Option<Reviews>,
    basic_info: Option<BasicInfo>,
    release: Option<Release>,
    assets: Option<Assets>,
    best_purchase_option: Option<Purchase>,
}

#[derive(Deserialize)]
struct WeightedTag {
    tagid: u32,
    #[serde(default)]
    weight: u32,
}

#[derive(Deserialize)]
struct Reviews {
    summary_filtered: Option<ReviewSummary>,
}

#[derive(Deserialize)]
struct ReviewSummary {
    #[serde(default)]
    review_count: u64,
    #[serde(default)]
    percent_positive: u8,
    review_score_label: Option<String>,
}

#[derive(Deserialize)]
struct BasicInfo {
    short_description: Option<String>,
}

#[derive(Deserialize)]
struct Release {
    steam_release_date: Option<i64>,
}

#[derive(Deserialize)]
struct Assets {
    asset_url_format: Option<String>,
    main_capsule: Option<String>,
    header: Option<String>,
}

#[derive(Deserialize)]
struct Purchase {
    final_price_in_cents: Option<String>,
    original_price_in_cents: Option<String>,
    formatted_final_price: Option<String>,
    formatted_original_price: Option<String>,
    #[serde(default)]
    discount_pct: u8,
    #[serde(default)]
    active_discounts: Vec<ActiveDiscount>,
}

#[derive(Deserialize)]
struct ActiveDiscount {
    discount_end_date: Option<i64>,
}

async fn get_items(
    http: &reqwest::Client,
    ids: &[u32],
    cc: Option<&str>,
    tag_count: u32,
) -> Result<Vec<BrowseItem>, String> {
    let mut out = Vec::new();
    for chunk in ids.chunks(50) {
        let input = serde_json::json!({
            "ids": chunk.iter().map(|id| serde_json::json!({ "appid": id })).collect::<Vec<_>>(),
            "context": { "language": "english", "country_code": cc.unwrap_or("US") },
            "data_request": {
                "include_basic_info": true,
                "include_tag_count": tag_count,
                "include_reviews": true,
                "include_release": true,
                "include_assets": true
            }
        });
        let encoded: String = url::form_urlencoded::byte_serialize(input.to_string().as_bytes()).collect();
        let body = get_json(http, &format!("{GET_ITEMS}?input_json={encoded}")).await?;
        let resp: ItemsResp = serde_json::from_value(body).map_err(|e| format!("unexpected response: {e}"))?;
        out.extend(resp.response.store_items);
    }
    Ok(out)
}

/// Store items for app ids, in the given order. Ids Steam doesn't return
/// (delisted, region-locked) are dropped.
pub(crate) async fn details(
    http: &reqwest::Client,
    tag_names: &HashMap<u32, String>,
    ids: &[u32],
    cc: Option<&str>,
    tag_count: u32,
) -> Result<Vec<StoreItem>, String> {
    let mut by_id: HashMap<u32, StoreItem> = get_items(http, ids, cc, tag_count)
        .await?
        .into_iter()
        .filter_map(|b| to_item(b, tag_names, tag_count as usize))
        .map(|i| (i.id.parse().unwrap_or(0), i))
        .collect();
    Ok(ids.iter().filter_map(|id| by_id.remove(id)).collect())
}

fn cents(s: &Option<String>) -> Option<i64> {
    s.as_deref()?.parse().ok()
}

fn to_item(b: BrowseItem, tag_names: &HashMap<u32, String>, tag_count: usize) -> Option<StoreItem> {
    let appid = b.appid?;
    if b.success != 1 || b.kind.unwrap_or(0) != 0 {
        return None;
    }
    let image_url = b.assets.as_ref().and_then(|a| {
        let format = a.asset_url_format.as_deref()?;
        let file = a.main_capsule.as_deref().or(a.header.as_deref())?;
        Some(format!("{ASSET_BASE}{}", format.replace("${FILENAME}", file)))
    });
    let price = b.best_purchase_option.as_ref().and_then(|p| {
        let final_ = cents(&p.final_price_in_cents)?;
        Some(Price {
            currency: String::new(),
            original: cents(&p.original_price_in_cents).unwrap_or(final_),
            final_,
            discount_percent: p.discount_pct,
            formatted_final: p.formatted_final_price.clone(),
            formatted_original: p.formatted_original_price.clone().filter(|_| p.discount_pct > 0),
        })
    });
    let discount_until = b
        .best_purchase_option
        .as_ref()
        .filter(|p| p.discount_pct > 0)
        .and_then(|p| p.active_discounts.iter().filter_map(|d| d.discount_end_date).min());
    let review = b.reviews.and_then(|r| r.summary_filtered).filter(|s| s.review_count > 0).map(|s| Review {
        percent_positive: s.percent_positive,
        count: s.review_count,
        label: s.review_score_label.unwrap_or_default(),
    });
    let tags = b.tags.iter().filter_map(|t| tag_names.get(&t.tagid).cloned()).take(tag_count).collect();
    Some(StoreItem {
        store: StoreId::Steam,
        id: appid.to_string(),
        title: b.name?,
        link: StoreLink::SteamApp { appid },
        image_url,
        image: None,
        price,
        free_from: None,
        free_until: None,
        discount_until,
        details: Some(ItemDetails {
            description: b.basic_info.and_then(|i| i.short_description).filter(|d| !d.is_empty()),
            tags,
            review,
            released: b.release.and_then(|r| r.steam_release_date),
            coming_soon: b.is_coming_soon,
            free_to_play: b.is_free,
        }),
    })
}

// ---------- recommendations ----------

/// The tags that best describe a set of played games: each seed's tags
/// count by its weight and by how strongly players voted for them.
fn taste(seeds: &[Seed], tags_by_app: &HashMap<u32, Vec<(u32, u32)>>) -> Vec<(u32, f64)> {
    let mut score: HashMap<u32, f64> = HashMap::new();
    for seed in seeds {
        let Some(tags) = tags_by_app.get(&seed.appid) else { continue };
        let top = tags.iter().map(|(_, w)| *w).max().unwrap_or(1).max(1) as f64;
        for (tag, weight) in tags {
            if GENERIC_TAGS.contains(tag) {
                continue;
            }
            *score.entry(*tag).or_default() += seed.weight * (*weight as f64 / top);
        }
    }
    let mut ranked: Vec<(u32, f64)> = score.into_iter().collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    ranked
}

/// Recommendations only include released games most players like.
fn well_reviewed(item: &StoreItem) -> bool {
    item.details.as_ref().is_some_and(|d| {
        !d.coming_soon && d.review.as_ref().is_some_and(|r| r.percent_positive >= 75 && r.count >= 200)
    })
}

/// Interleave several ranked id lists, dropping repeats and `exclude`d ids.
fn interleave(lists: &[Vec<u32>], exclude: &HashSet<u32>, limit: usize) -> Vec<u32> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let longest = lists.iter().map(Vec::len).max().unwrap_or(0);
    for i in 0..longest {
        for list in lists {
            if let Some(id) = list.get(i)
                && !exclude.contains(id)
                && seen.insert(*id)
            {
                out.push(*id);
                if out.len() == limit {
                    return out;
                }
            }
        }
    }
    out
}

pub(crate) async fn recommend(
    http: &reqwest::Client,
    tag_names: &HashMap<u32, String>,
    seeds: &[Seed],
    exclude: &HashSet<u32>,
    cc: Option<&str>,
) -> Result<Recommendations, String> {
    if seeds.is_empty() {
        return Ok(Recommendations::default());
    }
    let ids: Vec<u32> = seeds.iter().map(|s| s.appid).collect();
    let tags_by_app: HashMap<u32, Vec<(u32, u32)>> = get_items(http, &ids, cc, 12)
        .await?
        .into_iter()
        .filter_map(|b| Some((b.appid?, b.tags.iter().map(|t| (t.tagid, t.weight)).collect())))
        .collect();
    let ranked = taste(seeds, &tags_by_app);
    let top: Vec<u32> = ranked.iter().take(3).map(|(t, _)| *t).collect();
    let Some(&first) = top.first() else {
        return Ok(Recommendations::default());
    };

    // Best sellers having each pair of the strongest tags (a game must have
    // both), then the strongest tag alone to fill up.
    let pairs: Vec<Vec<u32>> = match top[..] {
        [a, b, c] => vec![vec![a, b], vec![a, c], vec![b, c]],
        [a, b] => vec![vec![a, b]],
        _ => Vec::new(),
    };
    let mut queries: Vec<DiscoverQuery> =
        pairs.into_iter().map(|tags| DiscoverQuery { tags, ..Default::default() }).collect();
    queries.push(DiscoverQuery { tags: vec![first], ..Default::default() });
    let mut lists = Vec::new();
    for q in &queries {
        match search_ids(http, q, cc).await {
            Ok(ids) => lists.push(ids),
            Err(e) => tracing::debug!("recommendation search failed: {e}"),
        }
    }
    // Extra candidates, since some won't pass the quality bar.
    let picks = interleave(&lists, exclude, PAGE * 2);
    let mut items = details(http, tag_names, &picks, cc, 4).await?;
    items.retain(well_reviewed);
    items.truncate(PAGE);

    // The seeds that contributed most to the top tag.
    let mut contributors: Vec<&Seed> = seeds
        .iter()
        .filter(|s| tags_by_app.get(&s.appid).is_some_and(|t| t.iter().any(|(id, _)| *id == first)))
        .collect();
    contributors.sort_by(|a, b| b.weight.total_cmp(&a.weight));
    Ok(Recommendations {
        items,
        tags: top.iter().filter_map(|t| tag_names.get(t).cloned()).collect(),
        based_on: contributors.iter().take(3).map(|s| s.title.clone()).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn builds_search_urls() {
        let q = DiscoverQuery { term: "hollow knight".into(), tags: vec![19, 122], ..Default::default() };
        let url = search_url(&q);
        assert!(url.contains("&term=hollow+knight") && url.contains("&tags=19%2C122"), "{url}");
        assert!(!url.contains("filter="), "a search term sorts by relevance");

        let q = DiscoverQuery { sort: DiscoverSort::Newest, price: PriceFilter::Free, start: 24, ..Default::default() };
        let url = search_url(&q);
        assert!(url.contains("&sort_by=Released_DESC") && url.contains("&maxprice=free") && url.contains("&start=24"));
        assert!(search_url(&DiscoverQuery::default()).contains("&filter=topsellers"));
    }

    #[test]
    fn reads_browse_items() {
        let names = HashMap::from([(122, "RPG".to_string()), (1742, "Story Rich".to_string())]);
        let b: BrowseItem = serde_json::from_value(json!({
            "appid": 1086940, "success": 1, "type": 0, "name": "Baldur's Gate 3",
            "tags": [{ "tagid": 122, "weight": 956 }, { "tagid": 999, "weight": 900 }, { "tagid": 1742, "weight": 678 }],
            "reviews": { "summary_filtered": { "review_count": 772390, "percent_positive": 96, "review_score_label": "Overwhelmingly Positive" }},
            "basic_info": { "short_description": "A story-rich RPG." },
            "release": { "steam_release_date": 1691074826 },
            "assets": { "asset_url_format": "steam/apps/1086940/${FILENAME}?t=1", "main_capsule": "abc/capsule_616x353.jpg" },
            "best_purchase_option": { "final_price_in_cents": "3899", "original_price_in_cents": "5999",
                "formatted_final_price": "$38.99", "formatted_original_price": "$59.99", "discount_pct": 35,
                "active_discounts": [{ "discount_end_date": 1799085600 }] }
        }))
        .unwrap();
        let item = to_item(b, &names, 4).unwrap();
        assert_eq!(
            item.image_url.as_deref(),
            Some(
                "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/1086940/abc/capsule_616x353.jpg?t=1"
            )
        );
        let p = item.price.unwrap();
        assert_eq!((p.final_, p.original, p.formatted_final.as_deref()), (3899, 5999, Some("$38.99")));
        assert_eq!(item.discount_until, Some(1799085600));
        let d = item.details.unwrap();
        assert_eq!(d.tags, ["RPG", "Story Rich"]);
        assert_eq!(d.review.unwrap().percent_positive, 96);

        let dlc: BrowseItem =
            serde_json::from_value(json!({ "appid": 1, "success": 1, "type": 4, "name": "DLC" })).unwrap();
        assert!(to_item(dlc, &names, 4).is_none());
        let f2p: BrowseItem =
            serde_json::from_value(json!({ "appid": 2, "success": 1, "type": 0, "name": "F2P", "is_free": true }))
                .unwrap();
        let f2p = to_item(f2p, &names, 4).unwrap();
        assert!(f2p.price.is_none() && f2p.details.unwrap().free_to_play);
    }

    #[test]
    fn taste_weights_play_time_and_skips_generic_tags() {
        let seeds = [
            Seed { appid: 1, title: "Lots".into(), weight: 10.0 },
            Seed { appid: 2, title: "Little".into(), weight: 1.0 },
        ];
        let tags =
            HashMap::from([(1, vec![(492, 1000), (122, 900), (1742, 300)]), (2, vec![(19, 1000), (1742, 1000)])]);
        let ranked: Vec<u32> = taste(&seeds, &tags).into_iter().map(|(t, _)| t).collect();
        assert_eq!(ranked, [122, 1742, 19], "Indie (492) is too generic to count");
    }

    #[test]
    fn interleaves_without_repeats_or_owned() {
        let lists = [vec![1, 2, 3], vec![2, 4], vec![5]];
        assert_eq!(interleave(&lists, &HashSet::from([4]), 10), [1, 2, 5, 3]);
        assert_eq!(interleave(&lists, &HashSet::new(), 2), [1, 2]);
    }
}
