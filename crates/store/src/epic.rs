//! Epic Games Store free-game promotions (opt-in; undocumented public feed).

use crate::steam::get_json;
use crate::{Price, StoreId, StoreItem, StoreLink};
use serde::Deserialize;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

const FREE_GAMES: &str = "https://store-site-backend-static.ak.epicgames.com/freeGamesPromotions?locale=en-US";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Element {
    title: String,
    id: String,
    product_slug: Option<String>,
    #[serde(default)]
    key_images: Vec<KeyImage>,
    catalog_ns: Option<CatalogNs>,
    #[serde(default)]
    offer_mappings: Option<Vec<Mapping>>,
    price: Option<PriceBlock>,
    promotions: Option<Promotions>,
}

#[derive(Deserialize)]
struct KeyImage {
    #[serde(rename = "type")]
    kind: String,
    url: String,
}

#[derive(Deserialize)]
struct CatalogNs {
    #[serde(default)]
    mappings: Option<Vec<Mapping>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Mapping {
    page_slug: Option<String>,
    page_type: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PriceBlock {
    total_price: TotalPrice,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TotalPrice {
    original_price: i64,
    currency_code: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Promotions {
    #[serde(default)]
    promotional_offers: Vec<OfferGroup>,
    #[serde(default)]
    upcoming_promotional_offers: Vec<OfferGroup>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OfferGroup {
    #[serde(default)]
    promotional_offers: Vec<Offer>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Offer {
    start_date: String,
    end_date: String,
    discount_setting: DiscountSetting,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DiscountSetting {
    /// Percent of the price that remains: 0 means free.
    discount_percentage: i64,
}

fn ts(s: &str) -> Option<i64> {
    OffsetDateTime::parse(s, &Rfc3339).ok().map(|t| t.unix_timestamp())
}

/// The free (0% of price remaining) window that is current, or else the next one.
fn free_window(p: &Promotions, now: i64) -> Option<(i64, i64)> {
    let windows = |groups: &[OfferGroup]| -> Vec<(i64, i64)> {
        groups
            .iter()
            .flat_map(|g| &g.promotional_offers)
            .filter(|o| o.discount_setting.discount_percentage == 0)
            .filter_map(|o| Some((ts(&o.start_date)?, ts(&o.end_date)?)))
            .filter(|(_, end)| *end > now)
            .collect()
    };
    let current = windows(&p.promotional_offers).into_iter().find(|(start, _)| *start <= now);
    current.or_else(|| windows(&p.upcoming_promotional_offers).into_iter().min_by_key(|(s, _)| *s))
}

fn slug(e: &Element) -> Option<String> {
    let clean = |s: &str| s.trim_end_matches("/home").trim_matches('/').to_string();
    let from_maps = |maps: &Option<Vec<Mapping>>| {
        maps.iter()
            .flatten()
            .find(|m| m.page_type.as_deref().is_none_or(|t| t == "productHome"))
            .and_then(|m| m.page_slug.as_deref().map(clean))
    };
    e.product_slug
        .as_deref()
        .map(clean)
        .filter(|s| !s.is_empty() && s != "[]")
        .or_else(|| from_maps(&e.offer_mappings))
        .or_else(|| e.catalog_ns.as_ref().and_then(|c| from_maps(&c.mappings)))
        .filter(|s| crate::valid_slug(s).is_ok())
}

pub(crate) fn parse(body: &serde_json::Value, now: i64) -> Result<Vec<StoreItem>, String> {
    let elements = body.pointer("/data/Catalog/searchStore/elements").ok_or("unexpected response: no elements")?;
    let elements: Vec<Element> =
        serde_json::from_value(elements.clone()).map_err(|e| format!("unexpected response: {e}"))?;
    Ok(elements
        .into_iter()
        .filter_map(|e| {
            let (from, until) = free_window(e.promotions.as_ref()?, now)?;
            let image = ["OfferImageWide", "DieselStoreFrontWide", "Thumbnail", "OfferImageTall"]
                .iter()
                .find_map(|k| e.key_images.iter().find(|i| i.kind == *k))
                .map(|i| i.url.clone());
            let link = slug(&e).map_or(StoreLink::EpicFreeGames, |slug| StoreLink::EpicProduct { slug });
            let price = e.price.as_ref().map(|p| &p.total_price).filter(|p| p.original_price > 0).map(|p| Price {
                currency: p.currency_code.clone(),
                original: p.original_price,
                final_: 0,
                discount_percent: 100,
                formatted_final: None,
                formatted_original: None,
            });
            Some(StoreItem {
                store: StoreId::Epic,
                id: e.id,
                title: e.title,
                link,
                image_url: image,
                image: None,
                price,
                free_from: Some(from),
                free_until: Some(until),
                discount_until: None,
                details: None,
            })
        })
        .collect())
}

pub(crate) async fn free_games(http: &reqwest::Client, cc: Option<&str>, now: i64) -> Result<Vec<StoreItem>, String> {
    let url = match cc {
        Some(cc) => format!("{FREE_GAMES}&country={cc}&allowCountries={cc}"),
        None => FREE_GAMES.to_string(),
    };
    parse(&get_json(http, &url).await?, now)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn element(title: &str, slug: Option<&str>, current: bool, pct: i64) -> serde_json::Value {
        let offer = json!([{ "promotionalOffers": [{
            "startDate": "2026-12-21T16:00:00.000Z", "endDate": "2026-12-28T16:00:00.000Z",
            "discountSetting": { "discountType": "PERCENTAGE", "discountPercentage": pct } }] }]);
        json!({
            "title": title, "id": format!("id-{title}"), "productSlug": slug,
            "keyImages": [{ "type": "Thumbnail", "url": "https://cdn1.epicgames.com/t" },
                          { "type": "OfferImageWide", "url": "https://cdn1.epicgames.com/w" }],
            "catalogNs": { "mappings": [] }, "offerMappings": [],
            "price": { "totalPrice": { "discountPrice": 0, "originalPrice": 1999, "currencyCode": "USD" } },
            "promotions": if current { json!({ "promotionalOffers": offer, "upcomingPromotionalOffers": [] }) }
                          else { json!({ "promotionalOffers": [], "upcomingPromotionalOffers": offer }) }
        })
    }

    #[test]
    fn finds_current_and_upcoming_free_games() {
        let now = ts("2026-12-22T00:00:00Z").unwrap();
        let body = json!({ "data": { "Catalog": { "searchStore": { "elements": [
            element("Free Now", Some("free-now/home"), true, 0),
            element("Mystery", None, false, 0),
            element("Half Off", Some("half-off"), true, 50),
            { "title": "No promo", "id": "x", "promotions": null }
        ]}}}});
        let items = parse(&body, now).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].link, StoreLink::EpicProduct { slug: "free-now".into() });
        assert_eq!(items[0].image_url.as_deref(), Some("https://cdn1.epicgames.com/w"));
        assert_eq!(items[0].price.as_ref().unwrap().original, 1999);
        assert!(items[0].free_from.unwrap() <= now && items[0].free_until.unwrap() > now);
        assert_eq!(items[1].link, StoreLink::EpicFreeGames, "no page yet");

        let later = ts("2027-01-01T00:00:00Z").unwrap();
        assert!(parse(&body, later).unwrap().is_empty(), "expired promotions drop out");
    }
}
