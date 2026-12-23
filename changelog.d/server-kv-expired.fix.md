**Expired `kv` rows are deleted.** Keys with a ttl, such as sessions and rate limits, stayed in the
database for good after they expired. Each write with a ttl now deletes up to 20 of them.
