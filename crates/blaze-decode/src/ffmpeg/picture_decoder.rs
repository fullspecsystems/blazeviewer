//! What makes a film's packets into pictures: FFmpeg, or Windows' own H.264 where our small FFmpeg has none (task #458).
//!
//! Both take packets and give frames in the same way, so posters, playback and Copy Frame needn't know which one it is. FFmpeg's context stays in
//! either case, as the facts about the film are in it. With Windows' decoder it's never opened.

use std::ops::{Deref, DerefMut};

use ffmpeg_next as ff;

pub struct PictureDecoder {
    film: ff::decoder::Video,
    #[cfg(windows)]
    windows: Option<super::windows_h264::H264>,
}

impl PictureDecoder {
    pub fn ffmpeg(film: ff::decoder::Video) -> Self {
        PictureDecoder {
            film,
            #[cfg(windows)]
            windows: None,
        }
    }

    /// For the stream at `index`, whose codec FFmpeg has no decoder for. Otherwise the reason, for the person watching.
    pub fn without_ffmpeg(ctx: &ff::format::context::Input, index: usize) -> Result<Self, String> {
        let stream = ctx.stream(index).ok_or("video stream vanished")?;
        #[cfg(windows)]
        if let Some(h264) = super::windows_h264::H264::open(&stream) {
            return Ok(PictureDecoder {
                film: unopened(stream.parameters())?,
                windows: Some(h264),
            });
        }
        Err(super::probe::why_no_decoder(ctx, stream.parameters().id())
            .unwrap_or_else(|| "FFmpeg decoder: Decoder not found".into()))
    }

    pub fn send_packet(&mut self, packet: &ff::Packet) -> Result<(), ff::Error> {
        #[cfg(windows)]
        if let Some(h264) = &mut self.windows {
            return h264.send(packet);
        }
        self.film.send_packet(packet)
    }

    pub fn send_eof(&mut self) -> Result<(), ff::Error> {
        #[cfg(windows)]
        if let Some(h264) = &mut self.windows {
            return h264.send_eof();
        }
        self.film.send_eof()
    }

    pub fn receive_frame(&mut self, frame: &mut ff::frame::Video) -> Result<(), ff::Error> {
        #[cfg(windows)]
        if let Some(h264) = &mut self.windows {
            return h264.receive(frame);
        }
        self.film.receive_frame(frame)
    }

    pub fn flush(&mut self) {
        #[cfg(windows)]
        if let Some(h264) = &mut self.windows {
            return h264.flush();
        }
        self.film.flush()
    }
}

/// The facts about a film in the form in which a decoder gives them, without one.
pub(super) fn unopened(of: ff::codec::Parameters) -> Result<ff::decoder::Video, String> {
    let context = ff::codec::context::Context::from_parameters(of)
        .map_err(|e| format!("FFmpeg decoder: {e}"))?;
    Ok(ff::decoder::Video(ff::decoder::Opened(context.decoder())))
}

impl Deref for PictureDecoder {
    type Target = ff::decoder::Video;

    fn deref(&self) -> &Self::Target {
        &self.film
    }
}

impl DerefMut for PictureDecoder {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.film
    }
}
