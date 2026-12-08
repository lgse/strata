// SPDX-License-Identifier: MIT

//! Streaming, bounded JSON decoder directly into [`mlua::Value`].
//!
//! Decodes JSON without building an intermediate `serde_json::Value` DOM on the Rust
//! host heap, enforcing hard input-byte, nesting-depth, and value-count limits while
//! periodically polling the VM's [`InterruptBudget`] (without pausing CPU accounting).

use std::borrow::Cow;
use std::fmt;

use mlua::{Lua, Value};
use serde::de::{DeserializeSeed, MapAccess, SeqAccess, Visitor};

use crate::runtime::InterruptBudget;

/// Maximum UTF-8 byte length accepted by `strata.json.decode` (4 MiB).
pub const MAX_JSON_INPUT_BYTES: usize = 4 * 1024 * 1024;
/// Maximum container nesting depth accepted by `strata.json.decode`.
pub const MAX_JSON_DEPTH: usize = 32;
/// Maximum decoded JSON values accepted in a single `strata.json.decode` call.
pub const MAX_JSON_VALUES: usize = 200_000;

const BUDGET_CHECK_INTERVAL: usize = 1_024;

/// Decodes a JSON string directly into a Luau [`Value`] without intermediate DOM allocation.
pub(crate) fn decode_json_to_lua(
    lua: &Lua,
    text: &str,
    budget: &InterruptBudget,
) -> mlua::Result<Value> {
    budget.check_abort()?;
    if text.len() > MAX_JSON_INPUT_BYTES {
        return Err(mlua::Error::RuntimeError(format!(
            "strata.json.decode: input exceeds maximum size ({MAX_JSON_INPUT_BYTES} bytes)"
        )));
    }

    let mut state = DecodeState {
        lua,
        budget,
        values_seen: 0,
        lua_error: None,
    };

    let mut de = serde_json::Deserializer::from_str(text);
    let seed = LuaJsonSeed {
        state: &mut state,
        depth: 0,
    };
    let result = seed.deserialize(&mut de).and_then(|val| {
        de.end()?;
        Ok(val)
    });

    match result {
        Ok(val) => {
            budget.check_abort()?;
            Ok(val)
        }
        Err(de_err) => {
            if let Some(lua_err) = state.lua_error.take() {
                return Err(lua_err);
            }
            if let Some(abort_err) = budget.abort_error() {
                return Err(abort_err);
            }
            Err(mlua::Error::RuntimeError(format!(
                "strata.json.decode: {de_err}"
            )))
        }
    }
}

struct DecodeState<'a> {
    lua: &'a Lua,
    budget: &'a InterruptBudget,
    values_seen: usize,
    lua_error: Option<mlua::Error>,
}

impl DecodeState<'_> {
    fn bump_value<E: serde::de::Error>(&mut self) -> Result<(), E> {
        self.values_seen += 1;
        if self.values_seen > MAX_JSON_VALUES {
            return Err(E::custom(format!(
                "JSON value count exceeded maximum ({MAX_JSON_VALUES})"
            )));
        }
        if self.values_seen.is_multiple_of(BUDGET_CHECK_INTERVAL)
            && let Err(err) = self.budget.check_abort()
        {
            self.lua_error = Some(err);
            return Err(E::custom("execution aborted"));
        }
        Ok(())
    }

    fn map_lua_err<T, E: serde::de::Error>(&mut self, res: mlua::Result<T>) -> Result<T, E> {
        match res {
            Ok(v) => Ok(v),
            Err(err) => {
                self.lua_error = Some(err);
                Err(E::custom("Luau allocation failed"))
            }
        }
    }
}

struct LuaJsonSeed<'a, 'b> {
    state: &'b mut DecodeState<'a>,
    depth: usize,
}

impl<'de> DeserializeSeed<'de> for LuaJsonSeed<'_, '_> {
    type Value = Value;

    fn deserialize<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        self.state.bump_value()?;
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for LuaJsonSeed<'_, '_> {
    type Value = Value;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a valid JSON value")
    }

    fn visit_bool<E: serde::de::Error>(self, v: bool) -> Result<Self::Value, E> {
        Ok(Value::Boolean(v))
    }

    fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<Self::Value, E> {
        Ok(Value::Number(v as f64))
    }

    fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Self::Value, E> {
        Ok(Value::Number(v as f64))
    }

    fn visit_f64<E: serde::de::Error>(self, v: f64) -> Result<Self::Value, E> {
        Ok(Value::Number(v))
    }

    fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
        let s = self.state.map_lua_err(self.state.lua.create_string(v))?;
        Ok(Value::String(s))
    }

    fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
        Ok(Value::Nil)
    }

    fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
        Ok(Value::Nil)
    }

    fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
    where
        A: SeqAccess<'de>,
    {
        if self.depth >= MAX_JSON_DEPTH {
            return Err(serde::de::Error::custom(format!(
                "JSON nesting depth exceeded maximum ({MAX_JSON_DEPTH})"
            )));
        }
        let table = self.state.map_lua_err(self.state.lua.create_table())?;
        let mut idx: usize = 1;
        while let Some(elem) = seq.next_element_seed(LuaJsonSeed {
            state: self.state,
            depth: self.depth + 1,
        })? {
            if !matches!(elem, Value::Nil) {
                self.state.map_lua_err(table.raw_set(idx, elem))?;
            }
            idx += 1;
        }
        Ok(Value::Table(table))
    }

    fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
    where
        A: MapAccess<'de>,
    {
        if self.depth >= MAX_JSON_DEPTH {
            return Err(serde::de::Error::custom(format!(
                "JSON nesting depth exceeded maximum ({MAX_JSON_DEPTH})"
            )));
        }
        let table = self.state.map_lua_err(self.state.lua.create_table())?;
        while let Some(key) = map.next_key::<Cow<'de, str>>()? {
            let val = map.next_value_seed(LuaJsonSeed {
                state: self.state,
                depth: self.depth + 1,
            })?;
            self.state.map_lua_err(table.raw_set(key.as_ref(), val))?;
        }
        Ok(Value::Table(table))
    }
}
