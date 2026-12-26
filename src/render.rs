//! JS decoder ported from Roadroller by Kang Seonghoon (2021, MIT) and Roadroller+.
//! Greek letters stand in for single-letter JS names.

use crate::model::{Column, HASH_MULTIPLIER, Property, QUOTE_OFFSET, SCALE, SURPRISE_LIMIT, WORD_MULTIPLIER};
use crate::params::CompressionParams;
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
fn short_selectors(columns: &[Column]) -> bool {
    columns.len() > 4 && columns.iter().all(|c| c.lags().all(|lag| lag < 10))
}

fn selectors(columns: &[Column]) -> String {
    let short = short_selectors(columns);
    let mut keys = Vec::with_capacity(columns.len());
    for column in columns {
        let properties = column.properties.iter().map(|&property| {
            let name = property as u8 as char;
            match (short, property) {
                (true, _) => name.to_string(),
                (false, Property::Byte) => "0".to_owned(),
                _ => format!("'{name}'"),
            }
        });
        let parts: Vec<_> = properties.chain(column.lags().map(|lag| lag.to_string())).collect();
        keys.push(parts.join(if short { "" } else { "," }));
    }
    if short { format!("'{}'.split(0)", keys.join("0")) } else { format!("[[{}]]", keys.join("],[")) }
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
        body.push_str(&format!("for(δ={text},π=0;π<{n};)δ=δ.split(String.fromCharCode(π++)),δ=δ.join(δ.shift());"));
    } else if n < 3 {
        body.push_str(&format!("δ={text};"));
        for (_, ch) in &p.abbrs {
            body.push_str(&format!("δ=δ.split(`{}`),δ=δ.join(δ.shift());", escape(*ch, false)));
        }
    } else {
        let mut set = [false; 128];
        for (_, ch) in &p.abbrs {
            set[usize::from(*ch)] = true;
        }

        let positive = char_class(&set, true);
        let negative = char_class(&set, false);
        let class = if negative.len() < positive.len() { negative } else { positive };
        body.push_str(&format!("for(δ={text};π=/[{class}]/.exec(δ);)δ=δ.split(π),δ=δ.join(δ.shift());"));
    }
    "δ".to_owned()
}

// Low bits hold the count, upper bits hold the signed prediction.
// A wider cell accommodates custom counts above the search limit.
fn count_bits(params: &CompressionParams) -> u32 {
    if params.model_max_count <= 63 { 6 } else { 15 }
}

fn update_count(params: &CompressionParams) -> String {
    let mask = (1 << count_bits(params)) - 1;
    let max = params.model_max_count - 1;
    let cap = if params.surprise { format!("{SURPRISE_LIMIT}/Math.abs(α),") } else { String::new() };
    format!("α=1+Math.min({cap}π[δ]&{mask},{max})|0")
}

// What to remember after decoding one byte.
fn remember_byte(params: &CompressionParams, quotes: &[u8]) -> String {
    let mut emit = match quotes {
        [] if params.class_models || params.word_model || params.byte_successor || params.pair_successor => {
            "ο[λ++]=ν-=128".to_owned()
        }
        [] => "ο[λ++]=ν-128".to_owned(),
        _ => format!("ο[λ++]=ν-=128,χ=χ?ν-χ&&χ:{}", quote_start(quotes)),
    };
    // Update the punctuation history only when the word ends. The named
    // properties of the array do not participate in the final spread.
    if params.word_model {
        let end = if params.class_models { "(ο.x=ν|ο.x<<7,ν==46)" } else { "ν==46" };
        write!(emit, ",ο.w=(α=ν|32)-97>>>0<26?(ο.w|0)*{WORD_MULTIPLIER}+α|0:ν>47&ν<58?48:{end}").unwrap();
    }
    emit.push_str(match (params.byte_successor, params.pair_successor) {
        (true, true) => ",ζ[Φ]=ζ[γ]=ζ[μ]=ν",
        (false, true) => ",ζ[γ]=ζ[Φ]=ν",
        (true, false) => ",ζ[μ]=ν",
        _ => "",
    });
    // The rolling word update already has ν|32 in α. The opening and
    // closing square brackets map to the corresponding braces.
    if params.class_models {
        let folded = if params.word_model { "α" } else { "(ν|32)" };
        write!(emit, ",ν==40|{folded}==123?(Γ=[μ<<2|ν>>5,ο.x,Γ],ο.x=0):(ν==41|{folded}==125)&&([ο.i,ο.x,Γ=[]]=Γ)")
            .unwrap();
    }
    emit
}

// Update the history keys and hash each column once for all seven bits.
fn hash_columns(params: &CompressionParams, columns: &[Column], quotes: &[u8]) -> String {
    let n = columns.len();
    let classes = columns.iter().take_while(|c| c.classes).count();
    // With no separate row for the second lag, read the low bits of
    // the previous marked byte before replacing it with the new one.
    let pair = if params.lag3_pairs {
        "ψ=ξ,ξ=μ&127,μ=ν|128,γ=μ<<7|ξ"
    } else if params.history == 2 {
        "ξ=μ&127,μ=ν|128,γ=μ<<7|ξ"
    } else {
        "γ=μ&127|(μ=ν|128)<<7"
    };
    // The selector array has at most 82 columns. The marked byte, pair
    // and triple keys start at 128, 16384 and 2097152 respectively.
    // Store successors there, beyond the selector list.
    let load = if params.byte_successor { "ο[λ]=ζ[μ]," } else { "" };
    let third = if params.lag3_pairs { "ψ" } else { "ο[λ-3]" };
    let triple = if params.pair_successor { format!("Φ={third}|γ<<7,") } else { String::new() };

    let mut top = String::new();
    if params.pair_successor {
        top.push_str("ο.p=ζ[γ],ο.t=ζ[Φ]|0,");
    }
    if params.class_models {
        top.push_str("ο.s=Γ[0]|0,");
    }
    if params.class_models && params.word_model {
        top.push_str("ο.o=ο.s&3,");
    }

    // In string selectors the space (lag zero) and digits precede every
    // property name. Compare characters to avoid converting names to NaN.
    let symbol = if short_selectors(columns) { "ο[δ<'a'?λ-δ:δ]" } else { "ο[δ>=0?λ-δ:δ]" };
    let symbol = if params.class_models {
        format!("((δ={symbol})>47&Δ<{classes}?δ<58?48:(δ|32)-97>>>0<26?δ&96:δ:δ)")
    } else if params.pair_successor || params.word_model {
        symbol.to_owned()
    } else {
        "ο[λ-δ]".to_owned()
    };
    let salt = if quotes.is_empty() { String::new() } else { format!("+(χ&&{QUOTE_OFFSET})") };
    format!(
        "for({pair},{triple}{load}{top}Δ=0;Δ<{n};Δ++){{\
        for(δ of(α=0,ζ[Δ]))α=α*{HASH_MULTIPLIER}+{symbol}|0;ω[Δ]=α*{HASH_MULTIPLIER}{salt}|0}}"
    )
}

// Emit the sum and the corresponding updates together. Keep the same
// grouping and floating-point addition order as Features::mix_width.
fn mixer(params: &CompressionParams, n: usize) -> (String, String) {
    // Row zero stores this byte's context hashes. Prefix rows start at one.
    // With no history, row 256 is free for the shared weights.
    let shared = match params.history {
        0 => format!("ω[{}+Δ]", 256 * n),
        3 if params.class_models => format!("ω[(ω[1]&8191|8192)*{n}+Δ]"),
        2 => format!("ω[(256|ξ)*{n}+Δ]"),
        3 if params.lag3_pairs => format!("ω[(256|ψ)*{n}+Δ]"),
        lag => format!("ω[(256|ο[λ-{lag}])*{n}+Δ]"),
    };
    let mut learn = format!("{shared}+=α");
    let mut sum = shared;
    if params.history == 3 && params.class_models {
        let stack = format!("ω[(ω[3]&4095|4096)*{n}+Δ]");
        write!(sum, "+{stack}").unwrap();
        write!(learn, ",{stack}+=α").unwrap();
    }
    if params.mixer_bias {
        sum.push_str("+.15");
    }
    let rate = params.recip_learning_rate;
    write!(sum, "+ω[μ*{n}+Δ]+ω[γ*{n}+Δ]+ω[ν*{n}+Δ]").unwrap();
    write!(learn, ",ω[μ*{n}+Δ]+=α/2,ω[γ*{n}+Δ]+=α").unwrap();
    if rate != params.pair_recip_learning_rate {
        write!(learn, "*{}", ratio(rate, params.pair_recip_learning_rate)).unwrap();
    }
    write!(learn, ",ω[ν*{n}+Δ]+=α").unwrap();

    // The unused high bit of the prefix row selects bytes one and three.
    // Rows above 65535 depend on bytes two and three.
    let transition = format!("ω[(μ<<8|ν)*{n}+Δ]");
    let skip = format!("ω[(μ<<8|128|ψ)*{n}+Δ]");
    let old = format!("ω[({}|ξ<<7|ψ)*{n}+Δ]", power(16, params.precision));
    let rows: &[String] = match (params.transition_model, params.lag3_pairs) {
        (true, true) => &[transition, skip, old],
        (true, false) => &[transition],
        (false, true) => &[skip, old],
        (false, false) => &[],
    };
    match rows {
        [] => {}
        [row] => write!(sum, "+{row}").unwrap(),
        _ => write!(sum, "+({})", rows.join("+")).unwrap(),
    }
    for row in rows {
        write!(learn, ",{row}+=α").unwrap();
    }
    (sum, learn)
}

fn decoder(params: &CompressionParams, columns: &[Column], len: usize, quotes: &[u8]) -> (String, String) {
    let n = columns.len();
    let init = format!("τ=ρ=λ={}0", if quotes.is_empty() { "" } else { "χ=" });
    let emit = remember_byte(params, quotes);
    let hashes = hash_columns(params, columns, quotes);
    let (sum, learn) = mixer(params, n);
    let rate = params.recip_learning_rate;
    let precision = params.precision;
    let width = precision + 1;
    let shift = count_bits(params);
    let half = SCALE / 2;

    // Evaluate the prediction error before reusing α for the count.
    let update = update_count(params);
    let delta = format!("β*{SCALE}-{half}-α");
    let delta = if params.surprise { format!("α={delta}") } else { delta };
    let base = match params.model_recip_base_count {
        1 => "1".to_owned(),
        2 => ".5".to_owned(),
        5 => ".2".to_owned(),
        10 => ".1".to_owned(),
        other => format!("1/{other}"),
    };

    let table = power(params.context_bits, precision);
    // Reuse the final word contribution, including its separate rounding.
    let (save_word, repeat_word) = if params.word_model { ("δ=", "-δ*3") } else { ("", "") };
    let lower_bound = power(22, precision);

    let rows = if params.lag3_pairs {
        81920
    } else if params.transition_model {
        65536
    } else {
        32768
    };
    // After the weights, cache the 1,024 rounded odds. Keep their 1e9
    // offset until use, leaving zero as the sentinel for an empty cell.
    // The next band fits all 65,536 compact states times two input bits.
    // Both keys are signed, so the offsets point inside their bands.
    let odds = (n * rows + half as usize).div_ceil(100000);
    let cache =
        if shift == 6 && params.surprise { format!("ω[{}e5+π[δ]*2+β]||=", odds + 1) } else { String::new() };
    let weights = format!("new Float64Array({}e5)", odds + if cache.is_empty() { 1 } else { 2 });

    // Save each column's log odds between the two passes in unused mixer
    // rows 384..4096. Reuse θ as the offset when a full row fits there.
    let scratch =
        if (384 * n..=4095 * n).contains(&(1usize << width)) { "θ".to_owned() } else { (512 * n).to_string() };

    // Keep the 127 possible prefixes next to each other within a column.
    // For quotient q and remainder r, the next rANS state is
    // r + q * frequency - start. Subtracting the other frequency
    // times q and the start from the old state avoids a second modulo.
    let address = format!("{table}-1&ω[Δ]+ν|Δ<<{}", params.context_bits);
    let body = format!(
        "for({init};λ<{len};{emit}){{\
        {hashes}\
        for(ν=1;ν<128;ν+=ν+β){{\
        for(Σ=Δ=0;τ<{lower_bound};τ=τ<<6|ι.charCodeAt(ρ++)&63);\
        for(;Δ<{n};Δ++)Σ-={save_word}({sum})*(ω[{scratch}+Δ]=(ω[{odds}e5+(α=π[{address}]>>{shift})]||=Math.atanh(α/{half})+1e9)-1e9);\
        Σ=(θ-1)/(1+Math.exp(Σ{repeat_word}+1e9-1e9))|1,β=τ%θ<Σ,\
        τ-=(β?θ-Σ:Σ)*(τ>>{width})+(β?0:Σ);\
        for(Δ=0;Δ<{n};Δ++)π[δ={address}]={cache}(α=π[δ]>>{shift})+({delta})/(({update})+{base})<<{shift}|α,\
        α=(β-Σ/θ)/{rate}*ω[{scratch}+Δ],{learn}}}}}"
    );
    (body, weights)
}

/// The payload uses safe six-bit digits. Only the decoder needs name substitution.
pub fn render(p: &Prepared, params: &CompressionParams, payload: &str, quotes: &[u8]) -> Result<String, String> {
    params.validate()?;
    if p.abbrs.iter().any(|(_, c)| !c.is_ascii()) {
        return Err("invalid decoder abbreviation".to_owned());
    }

    let columns: Vec<_> = params.predictors().collect();
    let selectors = selectors(&columns);
    let (mut body, weights) = decoder(params, &columns, p.code.len(), quotes);
    let mut output = dictionary(p, &mut body);

    // Restore the original UTF-16 units only after expanding the dictionary.
    if p.restore_unicode {
        output.push_str(r".replace(/\0(....)/g,(_,x)=>String.fromCharCode('0x'+x))");
    }

    let (mant, exp, _) = params.allocation(params.context_bits);
    let bits = params.context_bytes_per_entry() * 8;
    let width = params.precision + 1;
    // A zero-filled signed array starts every prediction at one half.
    let predictions = format!("new Int{bits}Array({mant}e{exp})");

    // The decoder runs in its own scope. The outer eval runs the game in
    // the page's scope, after all decoder temporaries have gone out of scope.
    // Γ is the delimiter stack, Δ indexes columns and Φ holds the triple key.
    let order = "ΓΔΦιθωπΣαβδλμνορτζγξψχ";
    // The single-letter assignment was selected by measuring ZIP sizes.
    let names = "hpydnufraoemxtsAlvcTMi";
    let mut script = format!("eval(((ι,θ=1<<{width},ω={weights},π={predictions},Σ,α,β,δ,λ,μ,ν,ο=[],ρ,τ");
    if !quotes.is_empty() {
        script.push_str(",χ");
    }
    if params.class_models {
        script.push_str(",Γ=[]");
    }
    if params.pair_successor {
        script.push_str(",Φ");
    }
    let lags = if params.lag3_pairs {
        ",ξ,ψ"
    } else if params.history == 2 {
        ",ξ"
    } else {
        ""
    };
    write!(script, ",γ{lags},Δ,ζ={selectors})=>{{{body}return {output}}})('").unwrap();

    let mut ids = [None; 128];
    for (c, id) in order.chars().zip(names.chars()) {
        ids[c as usize & 127] = Some(id);
    }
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
    fn compact_decoder_expressions() {
        let selectors = |p: &CompressionParams| selectors(&p.predictors().collect::<Vec<_>>());
        let mut params = CompressionParams {
            word_model: true,
            sparse_selectors: vec![0, 1, 5, 256],
            ..CompressionParams::default()
        };
        assert_eq!(selectors(&params), "'01031090w'.split(0)");
        params.sparse_selectors.push(513);
        assert_eq!(selectors(&params), "[[],[1],[3,1],[9],[10,1],['w']]");

        assert_eq!(quote_start(&[96, 34]), "ν%62==34&&ν");
        assert_eq!(ratio(1, 1_000_000), "0.000001");
        assert_eq!(ratio(1, 2_000_000), "5e-7");
    }

    #[test]
    fn decoder_switches_to_text_decoder_for_large_inputs() {
        let mut input = crate::prepare::prepare("var key=1;var key=2", true, 2).unwrap();
        let params = CompressionParams { context_bits: 10, ..CompressionParams::default() };
        let limit = TEXT_DECODER_THRESHOLD;
        for len in [limit - 1, limit] {
            input.code = "x".repeat(len);
            let script = render(&input, &params, "ABC", &[34, 39, 96]).unwrap();
            assert!(script.is_ascii() && !script.contains('\0'));
            assert_eq!(script.contains("new TextDecoder()"), len >= limit);
        }
    }
}
