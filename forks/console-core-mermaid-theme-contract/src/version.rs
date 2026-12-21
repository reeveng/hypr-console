use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ThemeContractVersion {
    authoring_schema_version: u32,
    expansion_version: u32,
    spec_schema_version: u32,
}

impl ThemeContractVersion {
    #[must_use]
    const fn new(
        authoring_schema_version: u32,
        expansion_version: u32,
        spec_schema_version: u32,
    ) -> Self {
        Self {
            authoring_schema_version,
            expansion_version,
            spec_schema_version,
        }
    }

    #[must_use]
    pub const fn authoring_schema_version(self) -> u32 {
        self.authoring_schema_version
    }

    #[must_use]
    pub const fn expansion_version(self) -> u32 {
        self.expansion_version
    }

    #[must_use]
    pub const fn spec_schema_version(self) -> u32 {
        self.spec_schema_version
    }
}

pub(crate) const THEME_CONTRACT_V1: ThemeContractVersion = ThemeContractVersion::new(1, 1, 1);

const AUTHORING_VERSION_REGISTRY: &[ThemeContractVersion] = &[THEME_CONTRACT_V1];

#[must_use]
pub const fn authoring_version_registry() -> &'static [ThemeContractVersion] {
    AUTHORING_VERSION_REGISTRY
}

pub fn resolve_authoring_version(
    authoring_schema_version: u32,
    expansion_version: u32,
) -> Result<ThemeContractVersion, ThemeContractVersionError> {
    AUTHORING_VERSION_REGISTRY
        .iter()
        .copied()
        .find(|version| {
            version.authoring_schema_version == authoring_schema_version
                && version.expansion_version == expansion_version
        })
        .ok_or(ThemeContractVersionError {
            authoring_schema_version,
            expansion_version,
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error(
    "unsupported theme authoring version tuple ({authoring_schema_version}, {expansion_version})"
)]
pub struct ThemeContractVersionError {
    authoring_schema_version: u32,
    expansion_version: u32,
}

impl ThemeContractVersionError {
    #[must_use]
    pub const fn authoring_schema_version(self) -> u32 {
        self.authoring_schema_version
    }

    #[must_use]
    pub const fn expansion_version(self) -> u32 {
        self.expansion_version
    }
}
