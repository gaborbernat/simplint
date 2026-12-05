use std::borrow::Cow;
use std::fmt::{Display, Formatter};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result};
use ruff_cache::{CacheKey, CacheKeyHasher};
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::Deserialize;

use super::read_table;
use crate::settings::Source;

// The `python` option as written: a path, or `false`. `true` would name no environment, so it is rejected.
#[derive(Clone)]
pub(crate) enum PythonOption {
    Path(PathBuf),
    Off,
}

impl<'de> Deserialize<'de> for PythonOption {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;

        impl serde::de::Visitor<'_> for Visitor {
            type Value = PythonOption;

            fn expecting(&self, formatter: &mut Formatter) -> std::fmt::Result {
                formatter.write_str("a path to a Python environment or interpreter, or `false`")
            }

            fn visit_str<E: serde::de::Error>(self, path: &str) -> Result<PythonOption, E> {
                Ok(PythonOption::Path(PathBuf::from(path)))
            }

            fn visit_bool<E: serde::de::Error>(self, value: bool) -> Result<PythonOption, E> {
                if value {
                    return Err(E::invalid_value(serde::de::Unexpected::Bool(true), &self));
                }
                Ok(PythonOption::Off)
            }
        }

        deserializer.deserialize_any(Visitor)
    }
}

impl JsonSchema for PythonOption {
    fn schema_name() -> Cow<'static, str> {
        "PythonOption".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({ "anyOf": [{ "type": "string" }, { "const": false }] })
    }
}

const SETTING: &str = "imports.python";

// Where a project's installed packages come from: found the way ty finds them, none, or the path simplint's setting
// names, anchored where the setting was written.
#[derive(Clone)]
pub(crate) enum Python {
    // ty's `environment.python` if the project's ty configuration sets one, else discovered as ty discovers it. The
    // `pyproject.toml` that holds the project's metadata comes with the value its `[tool.ty]` sets, if any.
    Discover { project_dir: PathBuf, pyproject: Option<(PathBuf, toml::Value)> },
    Off,
    Configured(Located),
}

// The path a setting names an environment at, with the file and key that set it; none for `--python`.
#[derive(Clone)]
pub(crate) struct Located {
    pub(crate) path: PathBuf,
    pub(crate) setting: Option<Setting>,
}

#[derive(Clone)]
pub(crate) struct Setting {
    pub(crate) file: Arc<Path>,
    pub(crate) key: &'static str,
    // ty's own setting rather than simplint's.
    ty: bool,
}

impl Python {
    pub(super) fn of(option: PythonOption, base: &Path, source: &Source) -> Self {
        match option {
            PythonOption::Off => Self::Off,
            PythonOption::Path(path) => Self::Configured(Located {
                path: base.join(path),
                setting: match source {
                    Source::Cli => None,
                    Source::File(file) => Some(Setting { file: Arc::clone(file), key: SETTING, ty: false }),
                },
            }),
        }
    }

    // ty's setting, which a project that sets no `python` of its own finds its environment through: from a `ty.toml`
    // in the project directory, which ty prefers, else from `[tool.ty]` of the project's `pyproject.toml`. A relative
    // path is anchored at the directory of the file that sets it. Only a run that looks for the environment reads it,
    // so a ty configuration simplint has no use for fails no run.
    pub(crate) fn ty(&self) -> Result<Option<Located>> {
        let Self::Discover { project_dir, pyproject } = self else {
            return Ok(None);
        };
        let ty_toml = project_dir.join("ty.toml");
        let (file, key, value) = if ty_toml.is_file() {
            let value = environment_python(&read_table(&ty_toml)?);
            (ty_toml, "environment.python", value)
        } else if let Some((path, value)) = pyproject {
            (path.clone(), "tool.ty.environment.python", Some(value.clone()))
        } else {
            return Ok(None);
        };
        let Some(value) = value else {
            return Ok(None);
        };
        let path = value.as_str().with_context(|| format!("`{key}` in {} must be a string", file.display()))?;
        let path = file.parent().expect("a configuration file lies in a directory").join(path);
        Ok(Some(Located { path, setting: Some(Setting { file: Arc::from(file), key, ty: true }) }))
    }
}

impl CacheKey for Python {
    fn cache_key(&self, state: &mut CacheKeyHasher) {
        match self {
            Self::Discover { .. } => 0u8.cache_key(state),
            Self::Off => 1u8.cache_key(state),
            Self::Configured(Located { path, .. }) => {
                2u8.cache_key(state);
                path.cache_key(state);
            }
        }
    }
}

impl Display for Python {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Discover { .. } => f.write_str("discover"),
            Self::Off => f.write_str("false"),
            Self::Configured(located) => located.fmt(f),
        }
    }
}

impl Display for Located {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        let path = self.path.display();
        match &self.setting {
            None => write!(f, "\"{path}\" (from `--python`)"),
            Some(Setting { file, key, ty: false }) => write!(f, "\"{path}\" (from `{key}` in `{}`)", file.display()),
            Some(Setting { file, key, ty: true }) => {
                write!(f, "\"{path}\" (from ty's `{key}` in `{}`)", file.display())
            }
        }
    }
}

// The `environment.python` the `[tool.ty]` table of a `pyproject.toml` sets.
pub(super) fn tool_ty_python(pyproject: &toml::Table) -> Option<toml::Value> {
    let ty = pyproject.get("tool")?.get("ty")?.as_table()?;
    environment_python(ty)
}

fn environment_python(table: &toml::Table) -> Option<toml::Value> {
    table.get("environment")?.as_table()?.get("python").cloned()
}
