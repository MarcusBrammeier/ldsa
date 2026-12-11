// Degenerate and periodic bitstreams through the FIR model with the 1e-6
// diagonal loading: the Levinson solve must never produce a model that fails
// to round-trip. These are the patterns that can make R exactly or nearly
// singular (silence, all ones, square waves, PRBS).

use ldsa_core::fir;

fn prbs(len: usize) -> Vec<u8> {
    let mut s = 0x1234_5678u32;
    let mut v = Vec::with_capacity(len);
    for _ in 0..len {
        s ^= s << 13;
        s ^= s >> 17;
        s ^= s << 5;
        v.push((s & 0xFF) as u8);
    }
    v
}

fn patterns() -> Vec<(&'static str, Vec<u8>)> {
    let n = 8192;
    vec![
        ("00", vec![0x00; n]),
        ("ff", vec![0xFF; n]),
        ("55", vec![0x55; n]),
        ("aa", vec![0xAA; n]),
        ("33", vec![0x33; n]),
        ("0f", vec![0x0F; n]),
        ("03", vec![0x03; n]),
        ("prbs", prbs(n)),
    ]
}

#[test]
fn pathological_streams_round_trip() {
    for (name, p) in patterns() {
        for (label, model) in [
            ("fit", fir::fit(&p)),
            ("fit_sampled16", fir::fit_sampled(&p, 16)),
            ("fit_sampled17", fir::fit_sampled(&p, 17)),
        ] {
            assert!(
                model.bin_scale >= 1,
                "{name}/{label}: bin_scale must stay non-zero"
            );
            let blob = fir::pack(&p, &model);
            assert!(!blob.is_empty(), "{name}/{label}: empty blob");
            let back = fir::unpack(&blob, p.len(), &model)
                .unwrap_or_else(|e| panic!("{name}/{label}: unpack failed: {e}"));
            assert_eq!(back, p, "{name}/{label}: round-trip mismatch");
        }
    }
}

#[test]
fn silence_and_square_waves_compress() {
    // A degenerate stream must not *expand*: even a zero-weight or wildly
    // quantised model has to beat raw for a constant or square-wave payload.
    let n = 8192;
    for (name, p) in [
        ("00", vec![0x00u8; n]),
        ("55", vec![0x55u8; n]),
        ("aa", vec![0xAAu8; n]),
    ] {
        let m = fir::fit(&p);
        let blob = fir::pack(&p, &m);
        assert!(
            blob.len() < p.len() / 2,
            "{name}: {} bytes for {} raw",
            blob.len(),
            p.len()
        );
    }
}
