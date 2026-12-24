//! JS decoder ported from Roadroller by Kang Seonghoon (2021, MIT) and Roadroller+.
//! Greek letters stand in for single-letter JS names.

use crate::params::{CompressionParams, rounded_contexts};
use crate::prepare::Prepared;
use std::fmt::Write;

const TEXT_DECODER_THRESHOLD: usize = 65_000;

fn power(n: u8, precision: u8) -> String {
    let width = precision + 1;
    match n {
        _ if n < 10 || n > precision + 10 => (1u32 << n).to_string(),
        _ if n < width => format!("θ/{}", 1 << (width - n)),
        _ if n > width => format!("θ*{}", 1 << (n - width)),
        _ => "θ".to_owned(),
    }
}

// JS switches to exponential notation below 1e-6.
fn ratio(n: u32, d: u32) -> String {
    let x = f64::from(n) / f64::from(d);
    if x < 1e-6 { format!("{x:e}") } else { x.to_string() }
}

// Single-digit lags can share a string with 0 as the separator. With just
// a few models, literal arrays save the cost of parsing that string.
fn selectors(params: &CompressionParams) -> String {
    let short = params.columns() > 4 && params.sparse_selectors.iter().all(|&s| s < 512);
    let (start, separator, word, end) =
        if short { ("'", "0", "w", "'.split(0).map(δ=>[...δ])") } else { ("[[", "],[", "'w'", "]]") };
    let mut code = String::from(start);

    // Space coerces to lag zero and "w" reads the word hash. The pair
    // uses a dummy lag. Its column index selects the pair lookup.
    if params.class_models {
        for mask in crate::params::CLASS_MASKS {
            for lag in (1..=mask.ilog2() + 1).rev() {
                write!(code, "{lag}").unwrap();
                if !short && lag > 1 {
                    code.push(',');
                }
            }
            code.push_str(separator);
        }
    }
    if params.byte_successor {
        code.push_str(if short { " 0" } else { "0],[" });
    }
    if params.pair_successor {
        code.push_str(if short { "20" } else { "2],[" });
    }

    let mut between = "";
    for &mask in &params.sparse_selectors {
        code.push_str(between);
        between = separator;
        let mut bits = mask & 0x7fff_ffff;
        while bits != 0 {
            let bit = bits.ilog2();
            bits ^= 1 << bit;
            write!(code, "{}{}", bit + 1, if short || bits == 0 { "" } else { "," }).unwrap();
        }
    }

    if params.word_model {
        code.push_str(between);
        code.push_str(word);
    }
    code.push_str(end);
    code
}

fn quote_start(quotes: &[u8]) -> String {
    let mut quotes = quotes.to_vec();
    quotes.sort_unstable();
    match quotes.as_slice() {
        [q] => format!("ν=={q}&&ν"),
        [34, 96] => "ν%62==34&&ν".to_owned(),
        _ => format!("({})&&ν", quotes.iter().map(|q| format!("ν=={q}")).collect::<Vec<_>>().join("|")),
    }
}

fn escape(c: u8, regex: bool) -> String {
    match c {
        // An adjacent digit would extend \0 into an octal escape in a character class.
        0 if regex => r"\x00",
        0 => r"\0",
        b'\r' => r"\r",
        b'\n' => r"\n",
        b'\\' => r"\\",
        b'`' if !regex => r"\`",
        b']' if regex => r"\]",
        b'-' if regex => r"\-",
        _ => return char::from(c).to_string(),
    }
    .to_owned()
}

fn char_class(set: &[bool; 128], positive: bool) -> String {
    let mut out = String::from(if positive { "" } else { "^" });
    let mut offset = 0;
    for span in set.chunk_by(|a, b| a == b) {
        let start = offset;
        offset += span.len() as u8;
        if span[0] != positive {
            continue;
        }

        if start == b'^' && out.is_empty() {
            out.push('\\');
        }
        out.push_str(&escape(start, true));
        if span.len() > 2 {
            out.push('-');
        }
        if span.len() > 1 {
            out.push_str(&escape(offset - 1, true));
        }
    }
    out
}

fn dictionary(p: &Prepared, body: &mut String) -> String {
    let large = p.code.len() >= TEXT_DECODER_THRESHOLD;
    let text = if large { "new TextDecoder().decode(new Uint8Array(ο))" } else { "String.fromCharCode(...ο)" };
    let n = p.abbrs.len();
    if n == 0 {
        return text.to_owned();
    }

    if !large && n > 1 && p.abbrs.iter().enumerate().all(|(i, (_, ch))| i == usize::from(*ch)) {
        body.push_str(&format!("for(κ={text},π=0;π<{n};)κ=κ.split(String.fromCharCode(π++)),κ=κ.join(κ.shift());"));
    } else if n < 3 {
        body.push_str(&format!("κ={text};"));
        for (_, ch) in &p.abbrs {
            body.push_str(&format!("κ=κ.split(`{}`),κ=κ.join(κ.shift());", escape(*ch, false)));
        }
    } else {
        let mut set = [false; 128];
        for (_, ch) in &p.abbrs {
            set[usize::from(*ch)] = true;
        }

        let positive = char_class(&set, true);
        let negative = char_class(&set, false);
        let class = if negative.len() < positive.len() { negative } else { positive };
        body.push_str(&format!("for(κ={text};π=/[{class}]/.exec(κ);)κ=κ.split(π),κ=κ.join(κ.shift());"));
    }
    "κ".to_owned()
}

fn update_count(params: &CompressionParams) -> String {
    let max = params.model_max_count;
    if params.miss_cap == 0 {
        return format!("κ[δ]+=κ[δ]<{max}");
    }

    let condition = if params.surprise {
        "Math.abs(α)>θ*3/16".to_owned()
    } else {
        format!("π[δ]>>{}^β", params.precision - 1)
    };
    format!("κ[δ]=Math.min(1+κ[δ],{condition}?{}:{max})", params.miss_cap)
}

// Preserve the order of the encoder's floating-point operations.
fn decoder(params: &CompressionParams, n: usize, len: usize, quotes: &[u8]) -> String {
    // Read each lag once per output byte. Repeated array lookups inside both
    // mixer passes are expensive at seven bits times every model column.
    let (shift_lags, second) = if params.lag3_pairs { ("ψ=ξ,ξ=ο[λ-2],", "ξ") } else { ("", "ο[λ-2]") };
    // Marker bits keep the prefix, history and pair rows disjoint.
    let shared = match params.history {
        0 => "ω[τ]".to_owned(),
        2 | 3 if params.lag3_pairs => {
            let byte = if params.history == 2 { "ξ" } else { "ψ" };
            format!("ω[(256|{byte})*{n}+τ]")
        }
        lag => format!("ω[(256|ο[λ-{lag}])*{n}+τ]"),
    };
    let transition = format!("ω[(μ<<8|ν)*{n}+τ]");
    // The unused high bit of the prefix row selects bytes one and three.
    // A separate row above 65535 depends on bytes two and three.
    let skip = format!("ω[(μ<<8|128|ψ)*{n}+τ]");
    let old = format!("ω[({}|ξ<<7|ψ)*{n}+τ]", power(16, params.precision));
    let (extra, learn) = match (params.transition_model, params.lag3_pairs) {
        (true, true) => (format!("+({transition}+{skip}+{old})"), format!(",{transition}+=α*2,{skip}+=α,{old}+=α")),
        (true, false) => (format!("+{transition}"), format!(",{transition}+=α*2")),
        (false, true) => (format!("+({skip}+{old})"), format!(",{skip}+=α,{old}+=α")),
        (false, false) => (String::new(), String::new()),
    };

    let init = format!("ο=[τ=ρ=λ={}0]", if quotes.is_empty() { "" } else { "χ=" });
    let emit = match quotes {
        [] if params.word_model || params.byte_successor || params.pair_successor => "ο[λ++]=ν-=128".to_owned(),
        [] => "ο[λ++]=ν-128".to_owned(),
        _ => format!("ο[λ++]=ν-=128,χ=χ?ν-χ&&χ:{}", quote_start(quotes)),
    };
    // Fold case for the letter test only. A dot seeds the next word with one.
    let word = if params.word_model { ",ο[0/0]=(ν|32)-97>>>0<26?(ο[0/0]|0)*997+ν|0:ν==46" } else { "" };

    // Complementing the marked byte and pair gives disjoint negative
    // indices below -128. Missing lags can only access -31 through -1.
    let (load, remember) =
        if params.byte_successor { ("ο[λ]=ο[~μ],", ",ο[~μ]=ο[~μ]<<12|ν") } else { ("", "") };
    let remember_pair = if params.pair_successor { ",ο[~γ]=ν" } else { "" };

    let bias = if params.mixer_bias { ".1+" } else { "" };
    let rate = params.recip_learning_rate;
    let factor = if rate == params.pair_recip_learning_rate {
        String::new()
    } else {
        format!("*{}", ratio(rate, params.pair_recip_learning_rate))
    };

    let precision = params.precision;
    let width = precision + 1;
    let scale = power(precision, precision);
    let shift = 29 - precision;
    let update = update_count(params);
    let delta = format!("β*{scale}-π[δ]");
    let delta = if params.surprise { format!("(α={delta})") } else { delta };
    let base = match params.model_recip_base_count {
        1 => "1".to_owned(),
        2 => ".5".to_owned(),
        5 => ".2".to_owned(),
        10 => ".1".to_owned(),
        other => format!("1/{other}"),
    };

    let table = power(params.context_bits, precision);
    let pair = crate::params::CLASS_MASKS.len() * usize::from(params.class_models) + usize::from(params.byte_successor);
    let symbol = if params.pair_successor { format!("ο[τ=={pair}?~γ:λ-δ]") } else { "ο[λ-δ]".to_owned() };
    let (map_args, symbol) = if params.class_models {
        (
            "(δ,τ)",
            format!("((δ={symbol})>47&&τ<{}?δ<58?48:(δ|32)-97>>>0<26?δ&96:δ:δ)", crate::params::CLASS_MASKS.len()),
        )
    } else {
        (if params.pair_successor { "(δ,τ)" } else { "δ" }, symbol)
    };
    let salt = if quotes.is_empty() { "" } else { "+(χ&&129)" };
    let lower_bound = power(22, precision);

    // Keep the previous byte in ν. The first byte uses 128|undefined, and
    // setting the marker bit again also works when ν already includes it.
    // Only the prefix and the resulting model addresses change per bit.
    format!(
        "for({init};λ<{len};{emit}{word}{remember}{remember_pair})\
        for({shift_lags}μ=128|ν,γ=μ<<7|{second},{load}ν=1,η=ζ.map({map_args}=>(α=0,δ.map(δ=>α=α*997+{symbol}|0),α*997{salt}));ν<128;ε=φ.map((δ,τ)=>(α=π[δ]+.5,\
        Σ-=({shared}+{bias}ω[μ*{n}+τ]+ω[γ*{n}+τ]+ω[ν*{n}+τ]{extra})*(α=Math.log(α/(θ/2-α))),α/{rate})),\
        Σ=~-θ/(1+Math.exp(Σ))|1,β=τ%θ<Σ,\
        τ=τ%θ+(β?Σ:θ-Σ)*(τ>>{width})-!β*Σ,\
        φ.map((δ,τ)=>(α=π[δ]+=({delta}<<{shift})/(({update})+{base})>>{shift},\
        α=(β-Σ/θ)*ε[τ],{shared}+=α,ω[μ*{n}+τ]+=α,ω[γ*{n}+τ]+=α{factor},ω[ν*{n}+τ]+=α{learn})),\
        ν+=ν+β)\
        for(Σ=0,φ=η.map((δ,τ)=>({table}-1&δ+ν)*{n}+τ);τ<{lower_bound};τ=τ*64|ι.charCodeAt(ρ++)&63);"
    )
}

/// The payload uses safe six-bit digits. Only the decoder needs name substitution.
pub fn render(p: &Prepared, params: &CompressionParams, payload: &str, quotes: &[u8]) -> Result<String, String> {
    params.validate()?;
    if p.abbrs.iter().any(|(_, c)| !c.is_ascii()) {
        return Err("invalid decoder abbreviation".to_owned());
    }

    let n = params.columns();
    let selectors = selectors(params);
    let mut body = decoder(params, n, p.code.len(), quotes);
    let mut output = dictionary(p, &mut body);

    // Restore the original UTF-16 units only after expanding the dictionary.
    if p.restore_unicode {
        output.push_str(r".replace(/\0(....)/g,(_,x)=>String.fromCharCode('0x'+x))");
    }

    let (mant, exp, _) = rounded_contexts((n as u64) << params.context_bits);
    let bits = params.precision.next_power_of_two().max(8);
    let count_bits = if params.model_max_count < 128 { 8 } else { 16 };
    let width = params.precision + 1;
    let rows = if params.lag3_pairs {
        81920
    } else if params.transition_model {
        65536
    } else {
        32768
    };
    let weights = format!("Array({}e5).fill(0)", (n * rows).div_ceil(100000));
    let predictions = format!("new Uint{bits}Array({mant}e{exp}).fill(1<<{})", params.precision - 1);
    let counts = format!("new Uint{count_bits}Array({mant}e{exp})");

    // The decoder runs in its own scope. The outer eval runs the game in
    // the page's scope, after all decoder temporaries have gone out of scope.
    let order = "ιθωπκΣαβδελμνορτφηζγξψχ";
    let names = if quotes.is_empty() { "wihMnamotgcprltedfxjuv" } else { "wihMnamotgcprltedfxjuvs" };
    let mut script = format!("eval(((ι,θ=1<<{width},ω={weights},π={predictions},κ={counts}");
    let mut ids = [None; 128];
    for (c, id) in order.chars().zip(names.chars()) {
        ids[c as usize & 127] = Some(id);
        // Map parameters δ and τ shadow the payload cursor and rANS state.
        // The lag variables and selector list are declared below.
        if !"ιθωπκδηζγξψ".contains(c) {
            script.push(',');
            script.push(id);
        }
    }
    let lags = if params.lag3_pairs { ",ξ,ψ" } else { "" };
    write!(script, ",η,γ{lags},ζ={selectors})=>{{{body}return {output}}})('").unwrap();

    let mut result = String::with_capacity(payload.len() + script.len() + 3);
    for c in script.chars() {
        let id = if c.is_ascii() { Some(c) } else { ids[c as usize & 127] };
        result.push(id.ok_or_else(|| format!("unbound decoder variable {c}"))?);
    }
    write!(result, "{payload}'))").unwrap();
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_offsets_use_single_digit_form_only_when_possible() {
        let mut params = CompressionParams {
            word_model: true,
            sparse_selectors: vec![0, 1, 5, 256],
            ..CompressionParams::default()
        };
        assert_eq!(selectors(&params), "'01031090w'.split(0).map(δ=>[...δ])");
        params.class_models = true;
        params.byte_successor = true;
        assert_eq!(selectors(&params), "'102103210543210876543210 001031090w'.split(0).map(δ=>[...δ])");
        params.sparse_selectors.push(513);
        params.pair_successor = true;
        assert_eq!(
            selectors(&params),
            "[[1],[2,1],[3,2,1],[5,4,3,2,1],[8,7,6,5,4,3,2,1],[0],[2],[],[1],[3,1],[9],[10,1],['w']]"
        );
        params.class_models = false;
        params.byte_successor = false;
        params.word_model = false;
        assert_eq!(selectors(&params), "[[2],[],[1],[3,1],[9],[10,1]]");

        assert_eq!(quote_start(&[96, 34]), "ν%62==34&&ν");
        assert_eq!(ratio(1, 1_000_000), "0.000001");
        assert_eq!(ratio(1, 2_000_000), "5e-7");
    }

    #[test]
    fn decoder_identifiers_and_text_conversion() {
        let mut input = crate::prepare::prepare("var key=1;var key=2", true, 2).unwrap();
        let limit = TEXT_DECODER_THRESHOLD;

        for (word_model, len) in [(false, 7), (true, limit - 1), (true, limit)] {
            input.code = "x".repeat(len);
            let params = CompressionParams { word_model, context_bits: 10, ..CompressionParams::default() };
            for quotes in [&[][..], &[34, 39, 96]] {
                let script = render(&input, &params, "ABC", quotes).unwrap();
                assert!(script.is_ascii() && !script.contains('\0'));
                assert!(script.contains("'ABC'"));
                assert_eq!(script.contains("String.fromCharCode(..."), len < limit);
                assert_eq!(script.contains("new TextDecoder().decode("), len >= limit);
            }
        }
    }
}
