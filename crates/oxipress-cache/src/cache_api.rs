//! Port of `wp-includes/cache.php`: the object cache API functions, each a thin
//! call into the request's [`ObjectCache`] (`$wp_object_cache`). The `*_multiple`,
//! salted and runtime-flush functions of cache-compat.php live in `cache_compat`.

use crate::{InvalidKey, ObjectCache};
use oxipress_php::{PhpArray, Value};

/// `wp_cache_add( $key, $data, $group = '', $expire = 0 )`.
pub fn wp_cache_add(
    cache: &mut ObjectCache,
    key: &Value,
    data: Value,
    group: &[u8],
    expire: i64,
) -> Result<bool, InvalidKey> {
    cache.add(key, data, group, expire)
}

/// `wp_cache_set( $key, $data, $group = '', $expire = 0 )`.
pub fn wp_cache_set(
    cache: &mut ObjectCache,
    key: &Value,
    data: Value,
    group: &[u8],
    expire: i64,
) -> Result<bool, InvalidKey> {
    cache.set(key, data, group, expire)
}

/// `wp_cache_replace( $key, $data, $group = '', $expire = 0 )`.
pub fn wp_cache_replace(
    cache: &mut ObjectCache,
    key: &Value,
    data: Value,
    group: &[u8],
    expire: i64,
) -> Result<bool, InvalidKey> {
    cache.replace(key, data, group, expire)
}

/// `wp_cache_get( $key, $group = '', $force = false, &$found = null )`: the value
/// (false when missing) and `$found`.
pub fn wp_cache_get(
    cache: &mut ObjectCache,
    key: &Value,
    group: &[u8],
    force: bool,
) -> Result<(Value, bool), InvalidKey> {
    let lookup = cache.get(key, group, force)?;
    Ok((lookup.value, lookup.found))
}

/// `wp_cache_delete( $key, $group = '' )`.
pub fn wp_cache_delete(
    cache: &mut ObjectCache,
    key: &Value,
    group: &[u8],
) -> Result<bool, InvalidKey> {
    cache.delete(key, group)
}

/// `wp_cache_incr( $key, $offset = 1, $group = '' )`: the new value, or false.
pub fn wp_cache_incr(
    cache: &mut ObjectCache,
    key: &Value,
    offset: &Value,
    group: &[u8],
) -> Result<Value, InvalidKey> {
    cache.adjust(key, offset, group, false)
}

/// `wp_cache_decr( $key, $offset = 1, $group = '' )`: the new value (never below
/// zero), or false.
pub fn wp_cache_decr(
    cache: &mut ObjectCache,
    key: &Value,
    offset: &Value,
    group: &[u8],
) -> Result<Value, InvalidKey> {
    cache.adjust(key, offset, group, true)
}

/// `wp_cache_flush()`.
pub fn wp_cache_flush(cache: &mut ObjectCache) -> bool {
    cache.flush()
}

/// `wp_cache_add_global_groups( $groups )`.
pub fn wp_cache_add_global_groups(cache: &mut ObjectCache, groups: &[Vec<u8>]) {
    cache.add_global_groups(groups);
}

impl ObjectCache {
    /// `WP_Object_Cache::add_multiple( array $data, $group = '', $expire = 0 )`.
    pub fn add_multiple(
        &mut self,
        data: &PhpArray,
        group: &[u8],
        expire: i64,
    ) -> Result<PhpArray, InvalidKey> {
        self.write_multiple(data, group, expire, true)
    }

    /// `WP_Object_Cache::set_multiple( array $data, $group = '', $expire = 0 )`.
    pub fn set_multiple(
        &mut self,
        data: &PhpArray,
        group: &[u8],
        expire: i64,
    ) -> Result<PhpArray, InvalidKey> {
        self.write_multiple(data, group, expire, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxipress_php::Key;

    fn s(v: &str) -> Value {
        Value::String(v.as_bytes().to_vec())
    }

    #[test]
    fn add_set_replace_incr_decr_follow_wp_object_cache() {
        let mut c = ObjectCache::new(false, 1);
        let k = s("k");
        assert_eq!(wp_cache_replace(&mut c, &k, Value::Int(1), b"g", 0), Ok(false));
        assert_eq!(wp_cache_add(&mut c, &k, Value::Int(5), b"g", 0), Ok(true));
        assert_eq!(wp_cache_add(&mut c, &k, Value::Int(6), b"g", 0), Ok(false));
        assert_eq!(wp_cache_get(&mut c, &k, b"g", false).unwrap(), (Value::Int(5), true));
        assert_eq!(wp_cache_incr(&mut c, &k, &Value::Int(3), b"g").unwrap(), Value::Int(8));
        assert_eq!(wp_cache_decr(&mut c, &k, &Value::Int(10), b"g").unwrap(), Value::Int(0));
        assert_eq!(wp_cache_incr(&mut c, &s("none"), &Value::Int(1), b"g").unwrap(), Value::Bool(false));
        assert_eq!(wp_cache_set(&mut c, &k, s("x"), b"g", 0), Ok(true));
        assert_eq!(wp_cache_replace(&mut c, &k, s("y"), b"g", 0), Ok(true));
        assert_eq!(wp_cache_get(&mut c, &k, b"g", false).unwrap().0, s("y"));
        assert_eq!(wp_cache_delete(&mut c, &k, b"g"), Ok(true));
        assert_eq!(wp_cache_get(&mut c, &k, b"g", false).unwrap(), (Value::Bool(false), false));
        wp_cache_set(&mut c, &k, s("z"), b"g", 0).unwrap();
        assert!(wp_cache_flush(&mut c));
        assert!(!wp_cache_get(&mut c, &k, b"g", false).unwrap().1);
    }

    #[test]
    fn add_multiple_keeps_existing_entries() {
        let mut c = ObjectCache::new(false, 1);
        c.set(&s("a"), Value::Int(1), b"g", 0).unwrap();
        let mut data = PhpArray::new();
        data.insert(Key::from_bytes(b"a".to_vec()), Value::Int(2));
        data.insert(Key::from_bytes(b"b".to_vec()), Value::Int(3));
        let out = c.add_multiple(&data, b"g", 0).unwrap();
        assert_eq!(out.get_bytes(b"a"), Some(&Value::Bool(false)));
        assert_eq!(out.get_bytes(b"b"), Some(&Value::Bool(true)));
        let out = c.set_multiple(&data, b"g", 0).unwrap();
        assert_eq!(out.get_bytes(b"a"), Some(&Value::Bool(true)));
        assert_eq!(c.get(&s("a"), b"g", false).unwrap().value, Value::Int(2));
    }
}
