//! The JSON file that says what to run against both builds.

use {
    anyhow::{Context, Result, bail, ensure},
    serde::{Deserialize, Deserializer, de::Error},
    solana_address::Address,
    std::{
        collections::BTreeMap,
        fs,
        path::{Path, PathBuf},
    },
};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    /// Address both builds are deployed at.
    #[serde(deserialize_with = "address")]
    pub program_id: Address,
    /// Other programs to deploy, with paths relative to the scenario file.
    #[serde(default)]
    pub programs: BTreeMap<String, PathBuf>,
    /// State every case starts from.
    #[serde(default)]
    pub accounts: Vec<AccountState>,
    pub cases: Vec<Case>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountState {
    #[serde(deserialize_with = "address")]
    pub pubkey: Address,
    pub lamports: u64,
    #[serde(deserialize_with = "address")]
    pub owner: Address,
    #[serde(default, deserialize_with = "hex")]
    pub data: Vec<u8>,
}

/// One instruction, run in its own transaction on a fresh copy of the state.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Case {
    pub name: String,
    #[serde(default)]
    pub accounts: Vec<AccountRef>,
    #[serde(default, deserialize_with = "hex")]
    pub data: Vec<u8>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountRef {
    #[serde(deserialize_with = "address")]
    pub pubkey: Address,
    #[serde(default)]
    pub signer: bool,
    #[serde(default)]
    pub writable: bool,
}

impl Scenario {
    pub fn load(path: &Path) -> Result<Self> {
        let text = fs::read_to_string(path)
            .with_context(|| format!("cannot read scenario {}", path.display()))?;
        let mut scenario: Self = serde_json::from_str(&text)
            .with_context(|| format!("invalid scenario {}", path.display()))?;
        ensure!(!scenario.cases.is_empty(), "scenario has no cases");
        let folder = path.parent().unwrap_or(Path::new(""));
        for program in scenario.programs.values_mut() {
            *program = folder.join(&*program);
        }
        Ok(scenario)
    }

    /// Keeps only the case called `name`.
    pub fn select(&mut self, name: &str) -> Result<()> {
        self.cases.retain(|case| case.name == name);
        if self.cases.is_empty() {
            bail!("scenario has no case named {name:?}");
        }
        Ok(())
    }
}

fn address<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Address, D::Error> {
    let text = String::deserialize(deserializer)?;
    text.parse()
        .map_err(|_| D::Error::custom(format!("{text:?} is not a base58 address")))
}

fn hex<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
    let text = String::deserialize(deserializer)?;
    let digits = text
        .chars()
        .map(|digit| digit.to_digit(16).map(|value| value as u8))
        .collect::<Option<Vec<u8>>>()
        .filter(|digits| digits.len() % 2 == 0)
        .ok_or_else(|| D::Error::custom("data must be an even number of hex digits"))?;
    Ok(digits
        .as_chunks()
        .0
        .iter()
        .map(|[high, low]| high << 4 | low)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(data: &str) -> Result<Scenario, serde_json::Error> {
        serde_json::from_str(&format!(
            r#"{{"program_id":"11111111111111111111111111111111",
                "cases":[{{"name":"a","data":"{data}"}}]}}"#
        ))
    }

    #[test]
    fn hex_data() {
        assert_eq!(parse("00ffA1").unwrap().cases[0].data, [0, 255, 0xa1]);
        assert!(parse("0").is_err());
        assert!(parse("zz").is_err());
        assert!(parse("é").is_err());
    }
}
