use super::*;
use std::time::Duration;

#[test]
fn entries_come_back_and_the_longest_unused_ones_are_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let cache = DiskCache::new(dir.path().join("new folder"));
    assert_eq!(cache.get(1), None);

    let long_ago = SystemTime::now() - Duration::from_secs(1000);
    for key in 0..MAX_ENTRIES as u64 {
        cache.put(key, &key.to_le_bytes());
        let file = File::open(cache.path(key)).unwrap();
        file.set_modified(long_ago + Duration::from_secs(key))
            .unwrap();
    }
    // 最早存的刚用过，该留下；第二早的让位。
    assert_eq!(cache.get(0), Some(0u64.to_le_bytes().to_vec()));
    cache.put(100, b"new");
    assert!(cache.get(0).is_some() && cache.get(100).is_some());
    assert_eq!(cache.get(1), None);
    assert_eq!(fs::read_dir(&cache.dir).unwrap().count(), MAX_ENTRIES);
}
