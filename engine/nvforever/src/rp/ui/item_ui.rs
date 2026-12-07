//! Source-backed presentation data for the mining tools shown in the Tools window.
//! Base values and weights mirror the authored FalloutRP plugin records. The Tools reply
//! supplies progression attributes. Rarity and descriptions are absent and remain unset.

use super::kit::{ItemRarity, Row};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ItemDefinition {
    pub key: &'static str,
    pub rarity: Option<ItemRarity>,
    pub description: Option<&'static str>,
    pub attributes: &'static [&'static str],
}

pub fn definition(form: &str) -> Option<ItemDefinition> {
    let form = form.trim_start_matches("0x").to_ascii_uppercase();
    let (key, attributes): (&'static str, &'static [&'static str]) = match form.as_str() {
        "0A000A00" => (
            "prospectors_pickaxe",
            &["Value: 251", "Weight: 8"],
        ),
        "0A000A01" => (
            "steel_pickaxe",
            &["Value: 453", "Weight: 9"],
        ),
        "0A000A02" => (
            "masterwork_pickaxe",
            &["Value: 1328", "Weight: 9"],
        ),
        "0A000A03" => (
            "grandmaster_pickaxe",
            &["Value: 3189", "Weight: 8"],
        ),
        _ => return None,
    };
    Some(ItemDefinition {
        key,
        rarity: None,
        description: None,
        attributes,
    })
}

/// PNG bytes are bundled with NVForever so the native RP kit never depends on a browser or
/// a player's Fallout archives. RP content assets remain the source art; these copies ship
/// with the engine client.
pub fn icon_bytes(key: &str) -> Option<&'static [u8]> {
    Some(match key {
        "prospectors_pickaxe" => {
            include_bytes!("../../../assets/rp/mining/prospectors_pickaxe.png")
        }
        "steel_pickaxe" => include_bytes!("../../../assets/rp/mining/steel_pickaxe.png"),
        "masterwork_pickaxe" => include_bytes!("../../../assets/rp/mining/masterwork_pickaxe.png"),
        "grandmaster_pickaxe" => {
            include_bytes!("../../../assets/rp/mining/grandmaster_pickaxe.png")
        }
        "copper_ore" => include_bytes!("../../../assets/rp/mining/copper_ore.png"),
        "zinc_ore" => include_bytes!("../../../assets/rp/mining/zinc_ore.png"),
        "iron_ore" => include_bytes!("../../../assets/rp/mining/iron_ore.png"),
        "nickel_ore" => include_bytes!("../../../assets/rp/mining/nickel_ore.png"),
        "silver_ore" => include_bytes!("../../../assets/rp/mining/silver_ore.png"),
        "tungsten_ore" => include_bytes!("../../../assets/rp/mining/tungsten_ore.png"),
        "titanium_ore" => include_bytes!("../../../assets/rp/mining/titanium_ore.png"),
        "uranium_ore" => include_bytes!("../../../assets/rp/mining/uranium_ore.png"),
        "sulfur" => include_bytes!("../../../assets/rp/mining/sulfur.png"),
        "saltpeter" => include_bytes!("../../../assets/rp/mining/saltpeter.png"),
        "iron_ingot" => include_bytes!("../../../assets/rp/mining/iron_ingot.png"),
        "copper_ingot" => include_bytes!("../../../assets/rp/mining/copper_ingot.png"),
        _ => return None,
    })
}

pub fn decorate_tool(row: &mut Row) {
    let Some(definition) = row.key.as_deref().and_then(definition) else {
        return;
    };
    row.item_icon = Some(definition.key);
    row.rarity = definition.rarity;
    row.description = definition.description.map(str::to_owned);
    row.item_attributes = definition
        .attributes
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pickaxe_details_match_the_authored_records_and_tools_catalogue() {
        let forms = ["0A000A00", "0A000A01", "0A000A02", "0A000A03"];
        let values = ["Value: 251", "Value: 453", "Value: 1328", "Value: 3189"];
        for (form, value) in forms.into_iter().zip(values) {
            let d = definition(form).unwrap();
            assert!(d.attributes.contains(&value));
            assert!(d.description.is_none());
            assert!(d.rarity.is_none());
        }
        assert!(
            definition("00004351").is_none(),
            "vanilla items keep their game presentation"
        );
    }
}
