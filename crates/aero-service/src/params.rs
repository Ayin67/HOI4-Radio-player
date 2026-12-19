//! Typed accessors over a JSON object of request params with uniform errors.

use aero_core::ApiError;
use serde_json::Value;

pub(crate) struct Params<'a> {
    map: &'a serde_json::Map<String, Value>,
}

impl<'a> Params<'a> {
    pub fn new(value: &'a Value) -> Self {
        // dispatch_inner guarantees an object
        Self { map: value.as_object().expect("params validated as object") }
    }

    /// A `Params` for an empty object (used by internal toggle helpers).
    pub fn empty() -> Params<'static> {
        static EMPTY: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
        Params::new(EMPTY.get_or_init(|| Value::Object(serde_json::Map::new())))
    }

    pub fn raw(&self, key: &str) -> Option<&Value> {
        self.map.get(key).filter(|v| !v.is_null())
    }

    /// The full params object as an owned JSON value.
    pub fn to_value(&self) -> Value {
        Value::Object(self.map.clone())
    }

    pub fn has(&self, key: &str) -> bool {
        self.raw(key).is_some()
    }

    pub fn str(&self, key: &str) -> Result<String, ApiError> {
        match self.raw(key) {
            Some(Value::String(s)) => Ok(s.clone()),
            Some(_) => Err(ApiError::invalid_params(format!("`{key}` must be a string"))),
            None => Err(ApiError::invalid_params(format!("missing required parameter `{key}`"))),
        }
    }

    pub fn opt_str(&self, key: &str) -> Result<Option<String>, ApiError> {
        match self.raw(key) {
            None => Ok(None),
            Some(Value::String(s)) => Ok(Some(s.clone())),
            Some(_) => Err(ApiError::invalid_params(format!("`{key}` must be a string"))),
        }
    }

    pub fn str_vec(&self, key: &str) -> Result<Vec<String>, ApiError> {
        match self.raw(key) {
            Some(Value::Array(arr)) => {
                let mut out = Vec::with_capacity(arr.len());
                for (i, v) in arr.iter().enumerate() {
                    match v {
                        Value::String(s) => out.push(s.clone()),
                        _ => return Err(ApiError::invalid_params(format!("`{key}[{i}]` must be a string"))),
                    }
                }
                Ok(out)
            }
            Some(_) => Err(ApiError::invalid_params(format!("`{key}` must be an array of strings"))),
            None => Err(ApiError::invalid_params(format!("missing required parameter `{key}`"))),
        }
    }

    pub fn opt_str_vec(&self, key: &str) -> Result<Option<Vec<String>>, ApiError> {
        match self.raw(key) {
            None => Ok(None),
            Some(_) => Ok(Some(self.str_vec(key)?)),
        }
    }

    pub fn u64(&self, key: &str) -> Result<u64, ApiError> {
        match self.raw(key) {
            Some(Value::Number(n)) => n
                .as_u64()
                .ok_or_else(|| ApiError::invalid_params(format!("`{key}` must be a non-negative integer"))),
            Some(_) => Err(ApiError::invalid_params(format!("`{key}` must be a non-negative integer"))),
            None => Err(ApiError::invalid_params(format!("missing required parameter `{key}`"))),
        }
    }

    pub fn opt_u64(&self, key: &str) -> Result<Option<u64>, ApiError> {
        match self.raw(key) {
            None => Ok(None),
            Some(_) => Ok(Some(self.u64(key)?)),
        }
    }

    pub fn u32(&self, key: &str) -> Result<u32, ApiError> {
        let v = self.u64(key)?;
        u32::try_from(v).map_err(|_| ApiError::invalid_params(format!("`{key}` is out of range")))
    }

    pub fn u32_or(&self, key: &str, default: u32) -> Result<u32, ApiError> {
        Ok(self.opt_u64(key)?.map(|v| u32::try_from(v).map_err(|_| ApiError::invalid_params(format!("`{key}` is out of range")))).transpose()?.unwrap_or(default))
    }

    pub fn opt_u32(&self, key: &str) -> Result<Option<u32>, ApiError> {
        match self.opt_u64(key)? {
            None => Ok(None),
            Some(v) => u32::try_from(v)
                .map(Some)
                .map_err(|_| ApiError::invalid_params(format!("`{key}` is out of range"))),
        }
    }

    pub fn bool(&self, key: &str) -> Result<bool, ApiError> {
        match self.raw(key) {
            Some(Value::Bool(b)) => Ok(*b),
            Some(_) => Err(ApiError::invalid_params(format!("`{key}` must be a boolean"))),
            None => Err(ApiError::invalid_params(format!("missing required parameter `{key}`"))),
        }
    }

    pub fn opt_bool(&self, key: &str) -> Result<Option<bool>, ApiError> {
        match self.raw(key) {
            None => Ok(None),
            Some(Value::Bool(b)) => Ok(Some(*b)),
            Some(_) => Err(ApiError::invalid_params(format!("`{key}` must be a boolean"))),
        }
    }

    pub fn f64(&self, key: &str) -> Result<f64, ApiError> {
        match self.raw(key) {
            Some(Value::Number(n)) => n
                .as_f64()
                .ok_or_else(|| ApiError::invalid_params(format!("`{key}` must be a number"))),
            Some(_) => Err(ApiError::invalid_params(format!("`{key}` must be a number"))),
            None => Err(ApiError::invalid_params(format!("missing required parameter `{key}`"))),
        }
    }

    pub fn opt_f64(&self, key: &str) -> Result<Option<f64>, ApiError> {
        match self.raw(key) {
            None => Ok(None),
            Some(_) => Ok(Some(self.f64(key)?)),
        }
    }

    pub fn obj(&self, key: &str) -> Result<serde_json::Map<String, Value>, ApiError> {
        match self.raw(key) {
            Some(Value::Object(m)) => Ok(m.clone()),
            Some(_) => Err(ApiError::invalid_params(format!("`{key}` must be an object"))),
            None => Err(ApiError::invalid_params(format!("missing required parameter `{key}`"))),
        }
    }

    /// Deserialize a required or optional parameter into a typed value.
    pub fn parse<T: serde::de::DeserializeOwned>(&self, key: &str) -> Result<T, ApiError> {
        let raw = self.raw(key).ok_or_else(|| ApiError::invalid_params(format!("missing required parameter `{key}`")))?;
        serde_json::from_value(raw.clone()).map_err(|e| ApiError::invalid_params(format!("`{key}`: {e}")))
    }

    pub fn parse_opt<T: serde::de::DeserializeOwned>(&self, key: &str) -> Result<Option<T>, ApiError> {
        match self.raw(key) {
            None => Ok(None),
            Some(v) => serde_json::from_value(v.clone())
                .map(Some)
                .map_err(|e| ApiError::invalid_params(format!("`{key}`: {e}"))),
        }
    }
}
