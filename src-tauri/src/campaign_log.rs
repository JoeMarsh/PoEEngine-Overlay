//! Interpret English reward notifications. Never use a zone visit, NPC dialogue,
//! a level, or a passive allocation as proof that an objective was completed.

use crate::client_log::{log_payload, parse_client_log_line, ClientLogEvent};

#[derive(Default)]
pub(crate) struct CampaignLog {
    area: String,
    previous: String,
    character: Option<String>,
}

impl CampaignLog {
    pub fn parse(&mut self, line: &str, level: u16) -> Option<ClientLogEvent> {
        let payload = log_payload(line);
        if payload.starts_with("[STARTUP] Game Start")
            || payload.starts_with("Abnormal disconnect")
            || (payload.starts_with("Async connecting to ") && payload.contains(".login."))
        {
            *self = Self::default();
            return None;
        }

        if let Some(event) = parse_client_log_line(line, level) {
            match &event {
                ClientLogEvent::ZoneEntered { area, .. } => {
                    let name = area.trim_start_matches("The ").replace('’', "'");
                    if self.area != name {
                        self.previous = std::mem::replace(&mut self.area, name);
                    }
                }
                ClientLogEvent::LevelUp { character, .. } => {
                    self.character = Some(character.clone());
                }
                ClientLogEvent::CampaignReward { .. } => unreachable!(),
            }
            return Some(event);
        }

        // System notices have a leading colon. Player chat has a channel or
        // speaker prefix, even if the body contains an exact reward message.
        let msg = payload.strip_prefix(": ")?;
        let objective = if msg == "You have received 2 Weapon Set Passive Skill Points." {
            // The adjacent "2 Passive Skill Points" line is the same award.
            self.book()?
        } else {
            let (who, reward) = msg.strip_suffix('.')?.split_once(" has received ")?;
            if who.is_empty() || !who.chars().all(|c| c.is_alphanumeric() || c == '_') {
                return None;
            }
            let id = self.stat(&plain_stat(reward))?;
            self.character = Some(who.to_owned());
            id
        };
        Some(ClientLogEvent::CampaignReward {
            character: self.character.clone(),
            objective,
        })
    }

    fn book(&self) -> Option<&'static str> {
        // Some books are used at a quest hand-in. Require the corresponding
        // return trip, since books from other zones can also be used in town.
        Some(match (self.area.as_str(), self.previous.as_str()) {
            ("Hunting Grounds", _) => "crowbell",
            ("Clearfell Encampment", "Ogham Farmlands" | "Ogham Village") => "lute",
            ("Keth", _) => "kabala",
            ("Ardura Caravan", "Deshar") => "final-letter",
            ("Jungle Ruins", _) => "silverfist",
            ("Aggorat", _) => "sacrifice",
            ("Journey's End", _) | ("Kingsmarch", "Journey's End") => "dark-mists",
            ("Halls of the Dead" | "Trial of the Ancestors", _) => "hinekora",
            ("Grand Arena", _) | ("Hideaway", "Grand Arena") => "veronica",
            ("Den of Pleasure", _) | ("Hideaway", "Den of Pleasure") => "armando",
            ("Oriana's Dream", _) => "oriana",
            ("Nexus of Nightmare", _) | ("Ziggurat Refuge", "Nexus of Nightmare") => "beast",
            _ => return None,
        })
    }

    fn stat(&self, reward: &str) -> Option<&'static str> {
        let area = self.area.as_str();
        Some(match reward {
            "+10% to Cold Resistance" => "winter-wolf",
            "+20 to maximum Life" => "candlemass",
            "+30 to Spirit" => match (area, self.previous.as_str()) {
                ("Freythorn", _) | ("Clearfell Encampment", "Freythorn") => "gembloom",
                ("Azak Bog", _) | ("Ziggurat Encampment", "Azak Bog") => "gemrot",
                _ => return None,
            },
            "+1 Charm Slot"
            | "30% increased Charm Charges gained"
            | "30% increased Charm Effect Duration" => "ancient-vows",
            "+10% to Lightning Resistance" => "garukhan",
            "+10% to Fire Resistance" => "blackjaw",
            "25% increased Stun Threshold"
            | "30% increased Elemental Ailment Threshold"
            | "25% increased Mana Regeneration Rate" => "venom",
            "5% increased maximum Mana" if area == "Eye of Hinekora" => "navali",
            "+5 to Dexterity" | "+5% to Lightning Resistance" => "tawhoa",
            "+5 to Intelligence" | "+5% to Cold Resistance" => "tasalio",
            "+5 to Strength" | "+5% to Fire Resistance" => "ngamahu",
            "30% increased Life Recovery from Flasks"
            | "30% increased Mana Recovery from Flasks" => "justice",
            "30% increased Armour, Evasion and Energy Shield"
            | "+15% of Armour also applies to Elemental Damage"
            | "Gain Deflection Rating equal to 12% of Evasion Rating"
            | "12% faster start of Energy Shield Recharge" => "karui",
            "5% increased maximum Life" if matches!(area, "Cisterns" | "Hideaway") => "vial",
            "+40 to Spirit" if matches!(area, "Blighted Crypt" | "Hideaway") => "gemcrust",
            _ => return None,
        })
    }
}

// The game writes both [Charm] and [Resistances|Cold Resistance].
fn plain_stat(mut text: &str) -> String {
    let mut result = String::new();
    while let Some((before, tag)) = text.split_once('[') {
        let Some((label, after)) = tag.split_once(']') else {
            break;
        };
        result.push_str(before);
        result.push_str(label.split_once('|').map_or(label, |(_, shown)| shown));
        text = after;
    }
    result.push_str(text);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOOK: &str = "[INFO Client 123] : You have received 2 Weapon Set Passive Skill Points.";

    fn reward(log: &mut CampaignLog, line: &str) -> Option<&'static str> {
        match log.parse(line, 30) {
            Some(ClientLogEvent::CampaignReward { objective, .. }) => Some(objective),
            _ => None,
        }
    }

    #[test]
    fn books_require_a_reward_and_an_unambiguous_route() {
        let mut log = CampaignLog::default();
        assert_eq!(reward(&mut log, BOOK), None);
        for (area, id) in [
            ("G1_11", "crowbell"),
            ("G1_13_1", ""),
            ("G1_town", "lute"),
            ("G2_4_1", "kabala"),
            ("G2_8a", ""),
            ("G2_town", "final-letter"),
            ("G3_3", "silverfist"),
            ("G3_16", "sacrifice"),
            ("G4_2_2", "dark-mists"),
            ("G4_town", "dark-mists"),
            ("G4_4_3", "hinekora"),
            ("G5_town", ""),
            ("G5_6", "veronica"),
            ("G5_town", "veronica"),
            ("G5_4", "armando"),
            ("G6_5", "oriana"),
            ("G6_6_2", "beast"),
            ("MapSavannah", ""),
        ] {
            let line =
                format!("[DEBUG Client 123] Generating level 30 area \"{area}\" with seed 1");
            assert_eq!(reward(&mut log, &line), None);
            assert_eq!(
                reward(&mut log, ": You have received 2 Passive Skill Points."),
                None
            );
            assert_eq!(
                reward(&mut log, BOOK),
                (!id.is_empty()).then_some(id),
                "{area}"
            );
        }
    }

    #[test]
    fn stat_markup_and_town_handins_are_recognized() {
        let mut log = CampaignLog::default();
        let spirit = ": Player_One has received +30 to [Spirit|Spirit].";
        assert_eq!(reward(&mut log, spirit), None);
        log.parse("You have entered Freythorn.", 12);
        log.parse("You have entered Clearfell Encampment.", 12);
        assert_eq!(reward(&mut log, spirit), Some("gembloom"));
        log.parse("You have entered The Azak Bog.", 40);
        assert_eq!(reward(&mut log, spirit), Some("gemrot"));
        assert_eq!(
            reward(&mut log, ": Player_One has received +1 [Charm] Slot."),
            Some("ancient-vows")
        );
        assert_eq!(
            reward(
                &mut log,
                ": Player_One has received +10% to [Resistances|Fire Resistance]."
            ),
            Some("blackjaw")
        );
        assert_eq!(
            reward(
                &mut log,
                ": Player_One has received +5 to [Strength|Strength]."
            ),
            Some("ngamahu")
        );
        assert_eq!(
            reward(
                &mut log,
                ": Player_One has received 5% increased maximum Life."
            ),
            None
        );
    }

    #[test]
    fn unrelated_messages_are_ignored_and_login_resets_context() {
        let mut log = CampaignLog::default();
        log.parse(": Example (Warrior) is now level 22", 21);
        log.parse("You have entered Keth.", 22);
        for msg in [
            ": #Player: You have received 2 Weapon Set Passive Skill Points.",
            ": Player: Player has received +20 to maximum Life.",
            ": You have received 2 Ritual Atlas Skill Points.",
            "Successfully allocated passive skill id: AscendancyRanger1Small1",
        ] {
            assert_eq!(reward(&mut log, msg), None);
        }
        assert!(
            matches!(log.parse(BOOK, 22), Some(ClientLogEvent::CampaignReward {
            character: Some(name), objective: "kabala",
        }) if name == "Example")
        );
        log.parse(
            "[INFO Client 1] Async connecting to ams.login.pathofexile2.com:123",
            22,
        );
        assert_eq!(reward(&mut log, BOOK), None);
        assert!(log.character.is_none());
    }
}
