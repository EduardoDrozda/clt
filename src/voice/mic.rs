//! O microfone padrão, pelo protocolo do PulseAudio (que o PipeWire e o WSLg
//! também falam), sem biblioteca do sistema.

use std::ffi::CString;
use std::io::{BufReader, Read};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use pulseaudio::protocol as p;

use super::segment::RATE;

/// Entrega o que o microfone ouve, em pedaços de 100 ms, até `stop`.
pub fn record(stop: &AtomicBool, mut heard: impl FnMut(&[i16])) -> Result<(), String> {
    let fail =
        |error: &dyn std::fmt::Display| crate::trf!("microphone: {error}", "microfone: {error}");
    let path = pulseaudio::socket_path_from_env().ok_or(crate::tr!(
        "no audio server found",
        "nenhum servidor de áudio encontrado"
    ))?;
    let mut sock = BufReader::new(UnixStream::connect(path).map_err(|e| fail(&e))?);
    sock.get_ref()
        .set_read_timeout(Some(Duration::from_secs(5)))
        .map_err(|e| fail(&e))?;
    // Sem arquivo de cookie, o servidor ainda espera os 256 bytes.
    let cookie = pulseaudio::cookie_path_from_env()
        .and_then(|path| std::fs::read(path).ok())
        .unwrap_or_else(|| vec![0; 256]);
    let auth = p::AuthParams {
        version: p::MAX_VERSION,
        supports_shm: false,
        supports_memfd: false,
        cookie,
    };
    p::write_command_message(sock.get_mut(), 0, &p::Command::Auth(auth), p::MAX_VERSION)
        .map_err(|e| fail(&e))?;
    let (_, reply) =
        p::read_reply_message::<p::AuthReply>(&mut sock, p::MAX_VERSION).map_err(|e| fail(&e))?;
    let version = p::MAX_VERSION.min(reply.version);

    let mut props = p::Props::new();
    props.set(p::Prop::ApplicationName, CString::from(c"CLT"));
    let name = p::Command::SetClientName(props);
    p::write_command_message(sock.get_mut(), 1, &name, version).map_err(|e| fail(&e))?;
    p::read_reply_message::<p::SetClientNameReply>(&mut sock, version).map_err(|e| fail(&e))?;

    let source = p::Command::GetSourceInfo(p::GetSourceInfo {
        name: Some(p::DEFAULT_SOURCE.to_owned()),
        ..Default::default()
    });
    p::write_command_message(sock.get_mut(), 2, &source, version).map_err(|e| fail(&e))?;
    let (_, source) =
        p::read_reply_message::<p::SourceInfo>(&mut sock, version).map_err(|e| fail(&e))?;

    let stream = p::Command::CreateRecordStream(p::RecordStreamParams {
        source_index: Some(source.index),
        sample_spec: p::SampleSpec {
            format: p::SampleFormat::S16Le,
            channels: 1,
            sample_rate: RATE as u32,
        },
        channel_map: p::ChannelMap::mono(),
        cvolume: Some(p::ChannelVolume::norm(1)),
        buffer_attr: p::stream::BufferAttr {
            fragment_size: RATE as u32 / 5,
            ..Default::default()
        },
        ..Default::default()
    });
    p::write_command_message(sock.get_mut(), 3, &stream, version).map_err(|e| fail(&e))?;
    p::read_reply_message::<p::CreateRecordStreamReply>(&mut sock, version)
        .map_err(|e| fail(&e))?;

    let mut bytes = Vec::new();
    while !stop.load(Ordering::Relaxed) {
        let message = p::read_descriptor(&mut sock).map_err(|e| fail(&e))?;
        if message.channel == u32::MAX {
            p::Command::read_tag_prefixed(&mut sock, version).map_err(|e| fail(&e))?;
            continue;
        }
        // O tamanho vem do servidor: nada de reservar o que ele mandar.
        if message.length > 1 << 20 {
            return Err(crate::tr!(
                "microphone: audio chunk too large",
                "microfone: pedaço de áudio grande demais"
            )
            .to_string());
        }
        bytes.resize(message.length as usize, 0);
        sock.read_exact(&mut bytes).map_err(|e| fail(&e))?;
        let samples: Vec<i16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| i16::from_le_bytes(*b))
            .collect();
        heard(&samples);
    }
    Ok(())
}
