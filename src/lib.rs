#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

pub mod app_updater;
pub mod binary_finder;
pub mod color_grade;
pub mod command_builder;
pub mod error;
pub mod models;
pub mod obs_ws;
pub mod parsers;
pub mod photo_stream;
pub mod platform;
pub mod process_controller;
pub mod scrcpy_downloader;
pub mod storage;
pub mod studio_logic;
pub mod svg_sanitize;
#[cfg(feature = "tauri-app")]
pub mod tauri_app;
pub mod window_mirror;
pub mod wireless_adb;

#[cfg(test)]
mod perf_benchmarks {
    use super::*;
    use std::hint::black_box;
    use std::time::Instant;

    fn build_h264_annexb_stream(target_bytes: usize) -> Vec<u8> {
        let sps = [0x67u8, 0x64, 0x00, 0x2A, 0xAC, 0xD9, 0x40, 0x78, 0x02, 0x27];
        let pps = [0x68u8, 0xEE, 0x0D, 0x8B];
        let mut stream = Vec::with_capacity(target_bytes + 512 * 1024);
        let mut frame = 0usize;
        while stream.len() < target_bytes {
            let is_idr = frame.is_multiple_of(30);
            if is_idr {
                stream.extend_from_slice(&[0, 0, 0, 1]);
                stream.extend_from_slice(&sps);
                stream.extend_from_slice(&[0, 0, 0, 1]);
                stream.extend_from_slice(&pps);
                stream.extend_from_slice(&[0, 0, 0, 1, 0x65, 0x88]);
                let payload_len = 256 * 1024;
                stream.extend((0..payload_len).map(|i| (((i * 37 + frame * 13) % 251) + 1) as u8));
            } else {
                stream.extend_from_slice(&[0, 0, 0, 1, 0x41, 0x9A]);
                let payload_len = 64 * 1024;
                stream.extend((0..payload_len).map(|i| (((i * 29 + frame * 7) % 251) + 1) as u8));
            }
            frame += 1;
        }
        // Trailing start code to flush the final AU during push
        stream.extend_from_slice(&[0, 0, 0, 1, 0x09, 0x10]);
        stream
    }

    fn old_wgc_scale_and_encode(
        src_bgra: &[u8],
        src_stride: usize,
        src_w: u32,
        src_h: u32,
        max_width: u32,
        last_rgba: &mut Vec<u8>,
    ) -> Option<Vec<u8>> {
        let cap_max = max_width.max(160);
        let (dst_w, dst_h) = if src_w > cap_max {
            let dw = cap_max;
            let dh = (((u64::from(src_h) * u64::from(dw)) / u64::from(src_w)) as u32).max(2);
            (dw, dh)
        } else {
            (src_w, src_h)
        };
        let need = (dst_w as usize)
            .saturating_mul(dst_h as usize)
            .saturating_mul(4);
        last_rgba.resize(need, 0);
        for dy in 0..(dst_h as usize) {
            let sy = (dy * (src_h as usize)) / (dst_h as usize);
            let row_slice = &src_bgra[sy * src_stride..sy * src_stride + (src_w as usize) * 4];
            let dst_row = dy * (dst_w as usize) * 4;
            for dx in 0..(dst_w as usize) {
                let sx = (dx * (src_w as usize)) / (dst_w as usize);
                let si = sx * 4;
                let di = dst_row + dx * 4;
                last_rgba[di] = row_slice[si + 2];
                last_rgba[di + 1] = row_slice[si + 1];
                last_rgba[di + 2] = row_slice[si];
                last_rgba[di + 3] = 255;
            }
        }
        let cloned = last_rgba.clone();
        window_mirror::encode_rgba_mirror_packet(dst_w, dst_h, &cloned)
    }

    #[test]
    #[ignore]
    fn bench_capture_stream_and_adb() {
        // 1. AnnexBAssembler::push (~16 MB realistic 1080p stream in 1-4 KB TCP chunks)
        let stream = build_h264_annexb_stream(16 * 1024 * 1024);
        let chunk_sizes = [1024usize, 1460, 2048, 3072, 4096, 1280, 2560];
        let t0 = Instant::now();
        let mut asm = photo_stream::AnnexBAssembler::new();
        let mut offset = 0usize;
        let mut ci = 0usize;
        let mut total_pkts = 0usize;
        let mut total_bytes = 0usize;
        while offset < stream.len() {
            let csz = chunk_sizes[ci % chunk_sizes.len()].min(stream.len() - offset);
            ci += 1;
            let pkts = asm.push(&stream[offset..offset + csz]);
            for p in pkts {
                total_pkts += 1;
                total_bytes += p.len();
            }
            offset += csz;
        }
        for p in asm.flush() {
            total_pkts += 1;
            total_bytes += p.len();
        }
        let annexb_ms = t0.elapsed().as_secs_f64() * 1000.0;
        println!(
            "[BENCH] 1_annex_b_16mb_chunks: {annexb_ms:.3} ms (input={:.2} MB, pkts={total_pkts}, out={:.2} MB)",
            stream.len() as f64 / (1024.0 * 1024.0),
            total_bytes as f64 / (1024.0 * 1024.0)
        );

        // 2. FramedPacketDecoder::push_packet (1,000 framed IDR + P-frames)
        let config_payload = [
            0u8, 0, 0, 1, 0x67, 0x64, 0x00, 0x2A, 0xAC, 0xD9, 0x40, 0x78, 0x02, 0x27, 0, 0, 0, 1,
            0x68, 0xEE, 0x0D, 0x8B,
        ];
        let idr_payload: Vec<u8> = [0u8, 0, 0, 1, 0x65, 0x88]
            .into_iter()
            .chain((0..(128 * 1024)).map(|i| (((i * 31) % 251) + 1) as u8))
            .collect();
        let p_payload: Vec<u8> = [0u8, 0, 0, 1, 0x41, 0x9A]
            .into_iter()
            .chain((0..(16 * 1024)).map(|i| (((i * 17) % 251) + 1) as u8))
            .collect();
        let t1 = Instant::now();
        let mut dec = photo_stream::FramedPacketDecoder::new();
        assert!(dec
            .push_packet(
                photo_stream::FramedPacketDecoder::FLAG_CONFIG,
                &config_payload
            )
            .is_none());
        let mut framed_out_bytes = 0usize;
        for i in 0u64..1000 {
            let is_idr = i % 30 == 0;
            let flags = if is_idr {
                photo_stream::FramedPacketDecoder::FLAG_KEY_FRAME | (i * 16_666)
            } else {
                i * 16_666
            };
            let payload = if is_idr { &idr_payload } else { &p_payload };
            let pkt = dec.push_packet(flags, payload).expect("decoded packet");
            framed_out_bytes += pkt.len();
            black_box(pkt);
        }
        let framed_ms = t1.elapsed().as_secs_f64() * 1000.0;
        println!(
            "[BENCH] 2_framed_decoder_1000: {framed_ms:.3} ms (out={:.2} MB)",
            framed_out_bytes as f64 / (1024.0 * 1024.0)
        );

        // 3. Window mirror frame scaling + BGRA->RGBA + packet encoding (60 frames each)
        let src_land_w = 1920u32;
        let src_land_h = 1080u32;
        let src_land: Vec<u8> = (0..(src_land_w * src_land_h * 4))
            .map(|i| (i.wrapping_mul(29)) as u8)
            .collect();
        let mut last_rgba = Vec::new();
        let mut land_bytes = 0usize;
        let t2 = Instant::now();
        for _ in 0..60 {
            let pkt = old_wgc_scale_and_encode(
                &src_land,
                (src_land_w * 4) as usize,
                src_land_w,
                src_land_h,
                768,
                &mut last_rgba,
            )
            .expect("land pkt");
            land_bytes += pkt.len();
            black_box(pkt);
        }
        let land_old_ms = t2.elapsed().as_secs_f64() * 1000.0;
        println!(
            "[BENCH] 3a_mirror_land_old_60f: {land_old_ms:.3} ms (bytes/frame={})",
            land_bytes / 60
        );

        let src_port_w = 1080u32;
        let src_port_h = 1920u32;
        let src_port: Vec<u8> = (0..(src_port_w * src_port_h * 4))
            .map(|i| (i.wrapping_mul(31)) as u8)
            .collect();
        last_rgba.clear();
        let mut port_bytes = 0usize;
        let t3 = Instant::now();
        for _ in 0..60 {
            let pkt = old_wgc_scale_and_encode(
                &src_port,
                (src_port_w * 4) as usize,
                src_port_w,
                src_port_h,
                768,
                &mut last_rgba,
            )
            .expect("port pkt");
            port_bytes += pkt.len();
            black_box(pkt);
        }
        let port_old_ms = t3.elapsed().as_secs_f64() * 1000.0;
        println!(
            "[BENCH] 3b_mirror_port_old_60f: {port_old_ms:.3} ms (bytes/frame={})",
            port_bytes / 60
        );

        let mut x_lut = Vec::new();
        let mut out_pkt = Vec::new();
        let mut land_new_bytes = 0usize;
        let t2n = Instant::now();
        for _ in 0..60 {
            let (w, h) = window_mirror::scale_bgra_to_rgba_packet(
                &src_land,
                (src_land_w * 4) as usize,
                src_land_w,
                src_land_h,
                768,
                &mut x_lut,
                &mut out_pkt,
            )
            .expect("land new pkt");
            black_box((w, h, out_pkt.as_slice()));
            land_new_bytes += out_pkt.len();
        }
        let land_new_ms = t2n.elapsed().as_secs_f64() * 1000.0;
        println!(
            "[BENCH] 3c_mirror_land_new_60f: {land_new_ms:.3} ms (bytes/frame={})",
            land_new_bytes / 60
        );

        x_lut.clear();
        let mut port_new_bytes = 0usize;
        let t3n = Instant::now();
        for _ in 0..60 {
            let (w, h) = window_mirror::scale_bgra_to_rgba_packet(
                &src_port,
                (src_port_w * 4) as usize,
                src_port_w,
                src_port_h,
                768,
                &mut x_lut,
                &mut out_pkt,
            )
            .expect("port new pkt");
            black_box((w, h, out_pkt.as_slice()));
            port_new_bytes += out_pkt.len();
        }
        let port_new_ms = t3n.elapsed().as_secs_f64() * 1000.0;
        println!(
            "[BENCH] 3d_mirror_port_new_60f: {port_new_ms:.3} ms (bytes/frame={})",
            port_new_bytes / 60
        );

        // 4. Subprocess spawn (50 iterations) vs ADB smart-socket TCP (50 iterations)
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("tokio runtime");
        rt.block_on(async {
            let t4 = Instant::now();
            let mut sub_bytes = 0usize;
            for _ in 0..50 {
                let out = process_controller::run_tool_async(
                    "/bin/sh",
                    &[
                        "-c",
                        "printf 'List of devices attached\\nABCDEF012345\\tdevice product:oriole model:Pixel_6 device:oriole transport_id:1\\n\\n'",
                    ],
                    5000,
                )
                .await;
                sub_bytes += out.stdout.len();
            }
            let sub_ms = t4.elapsed().as_secs_f64() * 1000.0;
            println!(
                "[BENCH] 4a_adb_subprocess_50x: {sub_ms:.3} ms (total_bytes={sub_bytes})"
            );

            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .expect("bind bench mock adb");
            let addr = listener.local_addr().expect("mock adb addr");
            let server = tokio::spawn(async move {
                let body = b"ABCDEF012345\tdevice product:oriole model:Pixel_6 device:oriole transport_id:1\n";
                let resp = format!("OKAY{:04x}{}", body.len(), String::from_utf8_lossy(body));
                for _ in 0..50 {
                    let (mut sock, _) = listener.accept().await.expect("accept");
                    let _ = sock.set_nodelay(true);
                    let mut req = [0u8; 18];
                    let _ = sock.read_exact(&mut req).await;
                    let _ = sock.write_all(resp.as_bytes()).await;
                }
            });

            let t4b = Instant::now();
            let mut tcp_devs = 0usize;
            for _ in 0..50 {
                let devs = process_controller::adb_smart_query_devices_at(addr)
                    .await
                    .expect("tcp query");
                tcp_devs += devs.len();
            }
            let tcp_ms = t4b.elapsed().as_secs_f64() * 1000.0;
            server.await.expect("mock adb server done");
            println!(
                "[BENCH] 4b_adb_smart_tcp_50x: {tcp_ms:.3} ms (devs={tcp_devs}, vs_sub={:.2}x)",
                sub_ms / tcp_ms
            );
        });
    }
}
