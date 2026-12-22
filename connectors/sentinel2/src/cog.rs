//! Reads a window of one resolution level of a cloud-optimised GeoTIFF through byte ranges.
//!
//! The `tiff` crate parses and unpacks; [`Sparse`] shows it the downloaded parts as if they were
//! the whole file.

use crate::utm::Zone;
use atlas_connector::{ConnectorError, Fetcher};
use futures_util::future::try_join_all;
use std::io::{Error, ErrorKind, Read, Seek, SeekFrom};
use tiff::decoder::{Decoder, DecodingResult};
use tiff::tags::Tag;

/// Holds the directories of all levels; in the Sentinel-2 archive they end before byte 3600.
const HEADER_BYTES: u64 = 16 * 1024;
/// One row of tiles. Real rows are below 300 KB; a corrupt directory must not cause a large download.
const MAX_ROW_BYTES: u64 = 4 * 1024 * 1024;

/// Ten times a Sentinel-2 tile; keeps the arithmetic on tile numbers far from overflow.
const MAX_SIDE: u32 = 100_000;

#[derive(Default)]
struct Sparse {
    parts: Vec<(u64, Vec<u8>)>,
    at: u64,
}

impl Read for Sparse {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let at = self.at;
        // The decompressor reads ahead beyond the end of a tile, so a gap is an end and not an error.
        let Some((start, data)) = self.parts.iter().find(|(start, data)| at >= *start && at < start + data.len() as u64) else {
            return Ok(0);
        };
        let n = (&data[(at - start) as usize..]).read(buf)?;
        self.at += n as u64;
        Ok(n)
    }
}

impl Seek for Sparse {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        let target = match to {
            SeekFrom::Start(p) => Some(p),
            SeekFrom::Current(d) => self.at.checked_add_signed(d),
            SeekFrom::End(_) => None,
        };
        self.at = target.ok_or_else(|| Error::new(ErrorKind::InvalidInput, "position is not available"))?;
        Ok(self.at)
    }
}

/// Where the raster lies: north-up, square pixels, in one UTM zone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub zone: Zone,
    /// Easting and northing of the north-west corner.
    pub west: f64,
    pub north: f64,
    /// Extent in metres.
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Level {
    pub width: u32,
    pub height: u32,
}

/// Pixel columns `x0..x1` and rows `y0..y1` of a level.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Window {
    pub x0: u32,
    pub y0: u32,
    pub x1: u32,
    pub y1: u32,
}

impl Window {
    pub fn width(&self) -> u32 {
        self.x1 - self.x0
    }

    pub fn height(&self) -> u32 {
        self.y1 - self.y0
    }
}

pub struct Cog {
    url: String,
    decoder: Decoder<Sparse>,
    pub placement: Placement,
    /// Finest first.
    pub levels: Vec<Level>,
}

fn unreadable(e: impl std::fmt::Display) -> ConnectorError {
    ConnectorError::schema(format!("GeoTIFF: {e}"))
}

impl Cog {
    pub async fn open(http: &Fetcher, url: &str) -> Result<Cog, ConnectorError> {
        let header = http.get_range(url, 0, HEADER_BYTES - 1).await?;
        let mut decoder = Decoder::new(Sparse { parts: vec![(0, header)], at: 0 }).map_err(unreadable)?;
        let placement = placement(&mut decoder)?;
        let mut levels = Vec::new();
        loop {
            let (width, height) = decoder.dimensions().map_err(unreadable)?;
            // GDAL writes overviews in descending order; anything else would break the choice of level.
            let sizes = 1..=MAX_SIDE;
            if !sizes.contains(&width)
                || !sizes.contains(&height)
                || levels.last().is_some_and(|l: &Level| width >= l.width)
                || levels.len() > 16
            {
                return Err(unreadable("unexpected sizes of the resolution levels"));
            }
            levels.push(Level { width, height });
            if !decoder.more_images() {
                break;
            }
            decoder.next_image().map_err(unreadable)?;
        }
        Ok(Cog { url: url.to_owned(), decoder, placement, levels })
    }

    /// The pixels of `window` in level `level`, row by row. Tiles missing from the file are zero.
    pub async fn read(&mut self, http: &Fetcher, level: usize, window: Window) -> Result<Vec<u8>, ConnectorError> {
        self.decoder.seek_to_image(level).map_err(unreadable)?;
        let Level { width, height } = self.levels[level];
        let (tile_width, tile_height) = self.decoder.chunk_dimensions();
        if ![tile_width, tile_height].iter().all(|side| (16..=4096).contains(side)) {
            return Err(unreadable("unexpected tile size"));
        }
        let offsets = self.decoder.get_tag_u64_vec(Tag::TileOffsets).map_err(unreadable)?;
        let sizes = self.decoder.get_tag_u64_vec(Tag::TileByteCounts).map_err(unreadable)?;
        let across = width.div_ceil(tile_width);
        let expected = (across * height.div_ceil(tile_height)) as usize;
        if offsets.len() != expected || sizes.len() != expected {
            return Err(unreadable("incomplete list of tiles"));
        }

        let columns = window.x0 / tile_width..=(window.x1 - 1) / tile_width;
        let rows = window.y0 / tile_height..=(window.y1 - 1) / tile_height;
        let mut requests = Vec::new();
        for row in rows.clone() {
            let tiles = columns.clone().map(|c| (row * across + c) as usize).filter(|&i| sizes[i] > 0);
            let (start, end) = tiles.fold((u64::MAX, 0), |(a, b), i| (a.min(offsets[i]), b.max(offsets[i].saturating_add(sizes[i]))));
            if end > start {
                if end - start > MAX_ROW_BYTES {
                    return Err(unreadable("a row of tiles is unreasonably large"));
                }
                requests.push((start, end - 1));
            }
        }
        let url = &self.url;
        let parts = try_join_all(requests.into_iter().map(|(a, b)| async move { http.get_range(url, a, b).await.map(|d| (a, d)) })).await?;
        self.decoder.inner().parts.extend(parts);

        let mut out = vec![0u8; window.width() as usize * window.height() as usize];
        for row in rows {
            for column in columns.clone() {
                let index = row * across + column;
                if sizes[index as usize] == 0 {
                    continue;
                }
                let (w, _) = self.decoder.chunk_data_dimensions(index);
                let DecodingResult::U8(tile) = self.decoder.read_chunk(index).map_err(unreadable)? else {
                    return Err(unreadable("expected one byte per pixel"));
                };
                let (left, top) = (column * tile_width, row * tile_height);
                let (x0, x1) = (window.x0.max(left), window.x1.min(left + w));
                for y in window.y0.max(top)..window.y1.min(top + tile_height) {
                    let from = ((y - top) * w + x0 - left) as usize;
                    let to = ((y - window.y0) * window.width() + x0 - window.x0) as usize;
                    let n = (x1 - x0) as usize;
                    let source = tile.get(from..from + n).ok_or_else(|| unreadable("a tile is too short"))?;
                    out[to..to + n].copy_from_slice(source);
                }
            }
        }
        Ok(out)
    }
}

fn placement(decoder: &mut Decoder<Sparse>) -> Result<Placement, ConnectorError> {
    let (width, height) = decoder.dimensions().map_err(unreadable)?;
    let scale = decoder.get_tag_f64_vec(Tag::ModelPixelScaleTag).map_err(unreadable)?;
    let tie = decoder.get_tag_f64_vec(Tag::ModelTiepointTag).map_err(unreadable)?;
    let keys = decoder.get_tag_u16_vec(Tag::GeoKeyDirectoryTag).map_err(unreadable)?;
    let ([sx, sy, ..], [i, j, _, west, north, _]) = (&scale[..], &tie[..]) else {
        return Err(unreadable("incomplete position"));
    };
    if sx != sy || !(0.1..=10_000.0).contains(sx) || (*i, *j) != (0.0, 0.0) || !west.is_finite() || !north.is_finite() {
        return Err(unreadable("unexpected orientation"));
    }
    // Key 3072 names the projected reference system by its EPSG code.
    let zone = keys.chunks_exact(4).skip(1).find(|k| k[0] == 3072).and_then(|k| Zone::from_epsg(k[3]));
    let zone = zone.ok_or_else(|| unreadable("not in a UTM zone"))?;
    Ok(Placement { zone, west: *west, north: *north, width: f64::from(width) * sx, height: f64::from(height) * sy })
}
