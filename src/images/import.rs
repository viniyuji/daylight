use crate::{
    Error, Result,
    domain::{Asset, Format},
    storage::Store,
};
use gdk_pixbuf::{InterpType, Pixbuf, PixbufLoader, prelude::*};
use std::{
    cell::Cell,
    fs::{File, OpenOptions},
    io::{Read, Seek, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
    rc::Rc,
    sync::atomic::{AtomicBool, Ordering},
};

const MAX_BYTES: u64 = 64 * 1024 * 1024;
const MAX_DIMENSION: i32 = 16_384;
const MAX_PIXELS: i64 = 80_000_000;
const THUMB_EDGE: i32 = 480;

pub fn import_image(store: &Store, path: &Path, cancelled: &AtomicBool) -> Result<Asset> {
    let import = || -> Result<Asset> {
        check_cancelled(cancelled)?;
        // Opening a FIFO must not block, even if a file was replaced just after selection.
        let mut source = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path)?;
        let metadata = source.metadata()?;
        if !metadata.is_file() || !path.is_absolute() {
            return Err(Error::new("Choose a regular local image file"));
        }
        check_size(metadata.len())?;
        let mut staging = store.stage_image()?;
        copy_bounded(&mut source, &mut staging, cancelled)?;
        let (format, image) = decode(staging.as_file_mut(), cancelled)?;
        let thumbnail = thumbnail(&image)?;
        check_cancelled(cancelled)?;
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        store.commit_image(
            staging,
            Asset {
                id: Store::new_id()?,
                format,
                name,
                width: image.width() as u32,
                height: image.height() as u32,
            },
            &thumbnail,
        )
    };
    import().map_err(|error| error.context(path.file_name().unwrap_or_default().to_string_lossy()))
}

pub fn rebuild_thumbnail(store: &Store, asset: &Asset) -> Result<()> {
    let target = store.thumbnail_path(&asset.id);
    if target.is_file() {
        return Ok(());
    }
    let path = store.asset_path(asset);
    if !path.symlink_metadata()?.is_file() {
        return Err(Error::new("The managed image is not a regular file"));
    }
    let (format, pixbuf) = decode(&mut File::open(path)?, &AtomicBool::new(false))?;
    if format != asset.format {
        return Err(Error::new("The managed image format changed"));
    }
    store.write_thumbnail(&asset.id, &thumbnail(&pixbuf)?)
}

fn check_size(size: u64) -> Result<()> {
    if size == 0 || size > MAX_BYTES {
        Err(Error::new(
            "Image files must be nonempty and at most 64 MiB",
        ))
    } else {
        Ok(())
    }
}

fn check_cancelled(cancelled: &AtomicBool) -> Result<()> {
    if cancelled.load(Ordering::Relaxed) {
        Err(Error::new("Import cancelled"))
    } else {
        Ok(())
    }
}

fn copy_bounded(source: &mut File, target: &mut impl Write, cancelled: &AtomicBool) -> Result<()> {
    let mut buffer = [0; 64 * 1024];
    let mut size = 0;
    loop {
        check_cancelled(cancelled)?;
        let n = source.read(&mut buffer)?;
        if n == 0 {
            return check_size(size);
        }
        size += n as u64;
        check_size(size)?;
        target.write_all(&buffer[..n])?;
    }
}

fn valid_dimensions(width: i32, height: i32) -> bool {
    (1..=MAX_DIMENSION).contains(&width)
        && (1..=MAX_DIMENSION).contains(&height)
        && i64::from(width) * i64::from(height) <= MAX_PIXELS
}

fn decode(file: &mut File, cancelled: &AtomicBool) -> Result<(Format, Pixbuf)> {
    check_size(file.metadata()?.len())?;
    file.rewind()?;
    let mut header = Vec::with_capacity(4096);
    file.take(4096).read_to_end(&mut header)?;
    let (content_type, _) = gio::content_type_guess(None::<&Path>, header.as_slice());
    let format = Format::from_mime_type(content_type.as_str()).ok_or_else(|| {
        Error::new("Unsupported image data. Choose a JPEG, PNG, WebP or AVIF file")
    })?;
    file.rewind()?;
    let loader = PixbufLoader::new();
    let too_large = Rc::new(Cell::new(false));
    loader.connect_size_prepared({
        let too_large = too_large.clone();
        move |loader, width, height| {
            if !valid_dimensions(width, height) {
                too_large.set(true);
                loader.set_size(1, 1);
            }
        }
    });
    let mut stream = || -> Result<()> {
        let mut buffer = [0; 64 * 1024];
        let mut total = 0;
        loop {
            check_cancelled(cancelled)?;
            let n = file.read(&mut buffer)?;
            if n == 0 || too_large.get() {
                return Ok(());
            }
            total += n as u64;
            check_size(total)?;
            loader.write(&buffer[..n])?;
        }
    };
    let streamed = stream();
    let closed = loader.close();
    if too_large.get() {
        return Err(Error::new(
            "Image dimensions exceed 16,384 pixels per side or 80 megapixels",
        ));
    }
    streamed?;
    closed.map_err(|error| {
        Error::from(error).context("The installed image decoder could not read this file")
    })?;
    check_cancelled(cancelled)?;
    let image = loader
        .pixbuf()
        .ok_or_else(|| Error::new("The decoder did not produce an image"))?;
    let oriented = image.apply_embedded_orientation().unwrap_or(image);
    if !valid_dimensions(oriented.width(), oriented.height()) {
        return Err(Error::new(
            "Image dimensions exceed 16,384 pixels per side or 80 megapixels",
        ));
    }
    Ok((format, oriented))
}

fn thumbnail(image: &Pixbuf) -> Result<Vec<u8>> {
    let (width, height) = (image.width(), image.height());
    let longest = width.max(height);
    let thumbnail = if longest > THUMB_EDGE {
        image
            .scale_simple(
                (width * THUMB_EDGE / longest).max(1),
                (height * THUMB_EDGE / longest).max(1),
                InterpType::Bilinear,
            )
            .ok_or_else(|| Error::new("Could not scale the image"))?
    } else {
        image.clone()
    };
    Ok(thumbnail.save_to_bufferv("png", &[])?)
}
