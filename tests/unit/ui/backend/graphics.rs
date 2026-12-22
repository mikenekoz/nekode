use super::*;
use unicode_width::UnicodeWidthStr;

fn image(shade: u8) -> Image {
    Image::from_rgba(2, 1, (2, 2), &[shade; 16])
}

fn upload(store: &mut ImageStore, image: &Image) -> (Option<u8>, String) {
    let mut out = Vec::new();
    let number = store.upload(image, &mut out).unwrap();
    (number, String::from_utf8(out).unwrap())
}

#[test]
fn an_image_is_sent_once_until_the_screen_is_cleared() {
    let mut store = ImageStore::new(ImageTransport::Direct);
    let image = image(7);
    let (number, sent) = upload(&mut store, &image);
    assert_eq!(number, Some(1));
    let id = store.full_id(1);
    let keys = format!("a=T,U=1,q=2,t=d,f=32,o=z,i={id},p=1,s=2,v=2,c=2,r=1,m=0;");
    assert!(sent.starts_with(&format!("\x1b_G{keys}")), "{sent:?}");
    assert!(sent.ends_with("\x1b\\"));

    assert_eq!(upload(&mut store, &image), (Some(1), String::new()));
    store.forget_uploads();
    assert_eq!(upload(&mut store, &image), (Some(1), sent));
}

#[test]
fn long_data_is_split_and_every_piece_is_silent() {
    let mut noise = 1u32;
    let mut next = || {
        noise = noise.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (noise >> 16) as u8
    };
    let pixels: Vec<u8> = (0..64 * 64 * 4).map(|_| next()).collect();
    let image = Image::from_rgba(8, 4, (64, 64), &pixels);
    let (_, sent) = upload(&mut ImageStore::new(ImageTransport::Direct), &image);
    let pieces: Vec<&str> = sent.split_terminator("\x1b\\").collect();
    assert!(pieces.len() > 2);
    for (i, piece) in pieces.iter().enumerate() {
        let (keys, data) = piece.split_once(';').unwrap();
        assert!(data.len() <= CHUNK);
        assert!(keys.contains("q=2"));
        let more = if i + 1 < pieces.len() { "m=1" } else { "m=0" };
        assert!(keys.ends_with(more));
    }
}

#[test]
fn the_oldest_image_makes_room_but_never_one_on_screen() {
    let mut store = ImageStore::new(ImageTransport::Direct);
    let images: Vec<Image> = (0..=MAX_IMAGES).map(|_| image(0)).collect();
    store.begin_frame();
    for (i, image) in images[..MAX_IMAGES].iter().enumerate() {
        assert_eq!(upload(&mut store, image).0, Some(i as u8 + 1));
    }
    assert_eq!(upload(&mut store, &images[MAX_IMAGES]).0, None);

    store.begin_frame();
    upload(&mut store, &images[0]);
    assert_eq!(upload(&mut store, &images[MAX_IMAGES]).0, Some(2));
}

#[test]
fn a_reused_number_replaces_the_old_size() {
    let mut store = ImageStore::new(ImageTransport::Direct);
    let wide = Image::from_rgba(9, 3, (2, 2), &[0; 16]);
    let mut sent = upload(&mut store, &wide).1;
    store.forget_uploads();
    sent += &upload(&mut store, &image(0)).1;

    // Ghostty 按（图片编号，p）登记大小，两次要落在同一条上。
    let key = format!("i={},p=1,", store.full_id(1));
    assert_eq!(sent.matches(&key).count(), 2);
}

#[test]
fn every_number_ever_used_is_deleted_on_exit() {
    let mut store = ImageStore::new(ImageTransport::Direct);
    for shade in 0..3 {
        upload(&mut store, &image(shade));
    }
    store.forget_uploads();
    upload(&mut store, &image(0));
    let mut out = Vec::new();
    store.delete_all(&mut out).unwrap();
    let out = String::from_utf8(out).unwrap();
    assert_eq!(out.matches("a=d,d=I").count(), 3);
}

#[test]
fn placeholders_take_one_cell() {
    let store = ImageStore::new(ImageTransport::Direct);
    for row in 0..297 {
        assert_eq!(store.placeholder(row, 296 - row).unwrap().width(), 1);
    }
    assert_eq!(store.placeholder(297, 0), None);
}

#[test]
fn tmux_gets_every_sequence_wrapped() {
    let mut store = ImageStore::new(ImageTransport::TmuxPassthrough);
    let (_, sent) = upload(&mut store, &image(1));
    assert!(sent.starts_with("\x1bPtmux;\x1b\x1b_Ga=T"));
    let mut out = Vec::new();
    store.delete_all(&mut out).unwrap();
    let id = store.full_id(1);
    let expected = tmux_passthrough(&format!("\x1b_Ga=d,d=I,q=2,i={id}\x1b\\"));
    assert_eq!(String::from_utf8(out).unwrap(), expected);
}
