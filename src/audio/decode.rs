//! `--file` decoding with symphonia: packets in, interleaved f32 out, chunk by chunk.

use std::fs::File;
use std::path::Path;

use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{CODEC_TYPE_NULL, Decoder, DecoderOptions};
use symphonia::core::errors::Error;
use symphonia::core::formats::{FormatOptions, FormatReader};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

pub struct FileDecoder {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn Decoder>,
    track: u32,
    buffer: Option<SampleBuffer<f32>>,
    pub sample_rate: u32,
    pub channels: usize,
}

impl FileDecoder {
    pub fn open(path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(|e| format!("cannot open {}: {e}", path.display()))?;
        let stream = MediaSourceStream::new(Box::new(file), Default::default());
        let mut hint = Hint::new();
        if let Some(extension) = path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(extension);
        }
        let unsupported = |e: Error| format!("cannot read {}: {e}", path.display());
        let probed = symphonia::default::get_probe()
            .format(
                &hint,
                stream,
                &FormatOptions::default(),
                &MetadataOptions::default(),
            )
            .map_err(unsupported)?;
        let format = probed.format;
        let track = format
            .tracks()
            .iter()
            .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
            .ok_or_else(|| format!("{} holds no audio track", path.display()))?;
        let params = &track.codec_params;
        let sample_rate = params
            .sample_rate
            .ok_or_else(|| format!("{}: unknown sample rate", path.display()))?;
        let channels = params.channels.map(|c| c.count()).unwrap_or(2).max(1);
        let decoder = symphonia::default::get_codecs()
            .make(params, &DecoderOptions::default())
            .map_err(unsupported)?;
        Ok(Self {
            track: track.id,
            format,
            decoder,
            buffer: None,
            sample_rate,
            channels,
        })
    }

    /// The next decoded samples (interleaved), or `None` at the end of the file.
    pub fn next_chunk(&mut self) -> Result<Option<&[f32]>, String> {
        loop {
            let packet = match self.format.next_packet() {
                Ok(packet) => packet,
                // Symphonia reports the end of the stream as an unexpected EOF.
                Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                    return Ok(None);
                }
                Err(e) => return Err(format!("reading the file: {e}")),
            };
            if packet.track_id() != self.track {
                continue;
            }
            let decoded = match self.decoder.decode(&packet) {
                Ok(decoded) => decoded,
                // A corrupt frame: skip it, as players do.
                Err(Error::DecodeError(_)) => continue,
                Err(e) => return Err(format!("decoding the file: {e}")),
            };
            let spec = *decoded.spec();
            // The buffer counts samples (all channels), the decoded packet frames.
            let needed = decoded.capacity() as u64;
            let needed_samples = needed as usize * spec.channels.count();
            if self
                .buffer
                .as_ref()
                .is_none_or(|b| b.capacity() < needed_samples)
            {
                self.buffer = Some(SampleBuffer::new(needed, spec));
            }
            let Some(buffer) = self.buffer.as_mut() else {
                unreachable!("just allocated");
            };
            buffer.copy_interleaved_ref(decoded);
            return Ok(Some(buffer.samples()));
        }
    }
}
