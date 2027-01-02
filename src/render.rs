//! JS decoder ported from Roadroller by Kang Seonghoon (2021, MIT) and Roadroller+.
//! Greek letters stand in for single-letter JS names.

use crate::model::{Column, HASH_MULTIPLIER, Property, QUOTE_OFFSET, SCALE, SURPRISE_LIMIT, WORD_MULTIPLIER};
use crate::params::{CompressionParams, SUCCESSOR_BITS, rounded_contexts};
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

// Adding lags 1 through 31 to '0' gives '1' through 'O', below all
// lowercase property names. One character per lag lets every model use
// the same loop. Zero ends each column, including empty histories.
fn selectors(columns: &[Column]) -> (String, &'static str) {
    let mut keys = String::new();
    let mut index = "λ-ν";
    for column in columns {
        keys.extend(column.properties.iter().map(|&property| property as u8 as char));
        for lag in column.lags() {
            if lag >= 10 {
                index = "λ+48-ν.charCodeAt()";
            }
            keys.push((b'0' + lag as u8) as char);
        }
        keys.push('0');
    }
    (keys, index)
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
        body.push_str(&format!("ν={text};for(Δ=0;Δ<{n};Δ++)ν=ν.split(String.fromCharCode(Δ)),ν=ν.join(ν.shift());"));
    } else if n < 3 {
        body.push_str(&format!("ν={text};"));
        for (_, ch) in &p.abbrs {
            body.push_str(&format!("ν=ν.split(`{}`),ν=ν.join(ν.shift());", escape(*ch, false)));
        }
    } else {
        let mut set = [false; 128];
        for (_, ch) in &p.abbrs {
            set[usize::from(*ch)] = true;
        }

        let positive = char_class(&set, true);
        let negative = char_class(&set, false);
        let class = if negative.len() < positive.len() { negative } else { positive };
        body.push_str(&format!("for(ν={text};Δ=/[{class}]/.exec(ν);)ν=ν.split(Δ),ν=ν.join(ν.shift());"));
    }
    "ν".to_owned()
}

// Low bits hold the count, upper bits hold the signed prediction.
// A wider cell accommodates custom counts above the search limit.
fn count_bits(params: &CompressionParams) -> u32 {
    if params.context_bytes_per_entry() == 2 { 6 } else { 15 }
}

fn update_count(params: &CompressionParams) -> String {
    let mask = (1 << count_bits(params)) - 1;
    let max = params.model_max_count - 1;
    // Truncate the surprise cap before taking the minimum. The prediction
    // stays strictly inside ±SCALE/2, so the squared error is nonzero.
    let cap = if params.surprise { format!("{SURPRISE_LIMIT}e4/α**2|0,") } else { String::new() };
    format!("α=1+Math.min({max},{cap}π[δ]&{mask})")
}

// The fast decoder reads selector character codes relative to '0'. Keep
// the corresponding numeric properties separate from the output bytes.
fn property(params: &CompressionParams, key: Property) -> String {
    if params.fast_decode { format!("b[{}]", key as u8 - b'0') } else { format!("ο.{}", key as u8 as char) }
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
    // Update the punctuation history only when the word ends.
    // Each use truncates the word hash to 32 bits, so its last multiply
    // can keep all 39 bits until the next hash or word update.
    let punctuation = property(params, Property::Punctuation);
    if params.word_model {
        let word = property(params, Property::Word);
        let end = if params.class_models {
            format!("({punctuation}=ν|{punctuation}<<7,ν==46)")
        } else {
            "ν==46".to_owned()
        };
        write!(emit, ",{word}=(α=ν|32)-97>>>0<26?{WORD_MULTIPLIER}*({word}|0)+α:ν>47&ν<58?48:{end}").unwrap();
    }
    emit.push_str(match (params.byte_successor, params.pair_successor) {
        (true, true) => ",π[γ]=π[Φ]=π[μ]=ν",
        (false, true) => ",π[γ]=π[Φ]=ν",
        (true, false) => ",π[μ]=ν",
        _ => "",
    });
    // The rolling word update already has ν|32 in α. The opening and
    // closing square brackets map to the corresponding braces.
    if params.class_models {
        let folded = if params.word_model { "α" } else { "(ν|32)" };
        let closed = property(params, Property::Closed);
        write!(emit, ",ν==40|{folded}==123?(Γ=[ν>>5|μ<<2,{punctuation},Γ],{punctuation}=0):ν==41|{folded}==125?[{closed},{punctuation},Γ=[]]=Γ:ν")
            .unwrap();
    }
    emit
}

// Update the history keys and hash each column once for all seven bits.
fn hash_columns(params: &CompressionParams, columns: &[Column], quotes: &[u8]) -> String {
    let classes = columns.iter().take_while(|c| c.classes).count();
    // With no separate row for the second lag, read the low bits of
    // the previous marked byte before replacing it with the new one.
    let pair = if params.lag3_pairs {
        "ψ=ξ,ξ=μ&127,μ=ν|128,γ=μ<<7|ξ"
    } else if params.history == 2 {
        "ξ=μ&127,μ=ν|128,γ=μ<<7|ξ"
    } else {
        "γ=127&μ|(μ=ν|128)<<7"
    };
    let mut top = if params.pair_successor {
        let third = if params.lag3_pairs { "ψ" } else { "ο[λ-3]" };
        let key = if pair.contains(',') { format!("({pair})") } else { pair.to_owned() };
        let pair = property(params, Property::Pair);
        let triple = property(params, Property::Triple);
        format!("{pair}=π[{key}],{triple}=π[Φ={third}|γ<<7]")
    } else {
        pair.to_owned()
    };
    if params.byte_successor {
        write!(top, ",{}=π[μ]", property(params, Property::Byte)).unwrap();
    }
    if params.class_models {
        write!(top, ",{}=Γ[0]|0", property(params, Property::Open)).unwrap();
    }
    if params.class_models && params.word_model {
        write!(top, ",{}=Γ[0]&3", property(params, Property::Kind)).unwrap();
    }

    let (keys, index) = selectors(columns);
    let symbol = if params.fast_decode { "ν<32?ο[λ-ν]:b[ν]".to_owned() } else { format!("ο[ν<`a`?{index}:ν]") };
    // Only fold the initial class columns. The digit test also occurs in
    // the word model, giving DEFLATE a second copy of the same expression.
    let (read, symbol) = if classes > 0 {
        (format!("ν={symbol},"), format!("(Δ>{}?ν:ν>47&ν<58?48:(ν|32)-97>>>0<26?96&ν:ν)", classes - 1))
    } else if params.fast_decode {
        (String::new(), format!("({symbol})"))
    } else if params.byte_successor || params.pair_successor || params.word_model {
        (String::new(), symbol)
    } else {
        (String::new(), format!("ο[{index}]"))
    };
    let salt = if quotes.is_empty() { String::new() } else { format!("+(χ&&{QUOTE_OFFSET})") };
    let hash = format!("{read}α={HASH_MULTIPLIER}*α+{symbol}|0");
    let value = format!("{HASH_MULTIPLIER}*α{salt}");
    if params.fast_decode {
        let len = keys.len();
        format!("{top};for(α=Δ=j=0;j<{len};)(ν=`{keys}`.charCodeAt(j++)-48)?({hash}):(ω[Δ++]={value},α=0);")
    } else {
        format!("{top};for(ν of(α=Δ=0,`{keys}`))ν<`1`?(ω[Δ++]={value},α=0):({hash});")
    }
}

// Emit the sum and the corresponding updates together. Keep the same
// grouping and floating-point addition order as Features::mix_width.
fn mixer(params: &CompressionParams, n: usize) -> (String, String, String) {
    // Writes to the weight array can prevent JS from hoisting these
    // reads from row zero. Share each offset across both column loops.
    let mut setup = String::new();
    let mut row = |name: char, key: String| {
        if params.fast_decode {
            write!(setup, "let {name}=({key})*{n};").unwrap();
            format!("ω[{name}+Δ]")
        } else {
            format!("ω[({key})*{n}+Δ]")
        }
    };
    // Row zero stores this byte's context hashes. Prefix rows start at one.
    // With no history, row 256 is free for the shared weights.
    let shared = match params.history {
        0 => format!("ω[{}+Δ]", 256 * n),
        3 if params.class_models => {
            let rows = power(13, params.precision);
            row('B', format!("ω[1]&{rows}-1|{rows}"))
        }
        2 => format!("ω[(256|ξ)*{n}+Δ]"),
        3 if params.lag3_pairs => format!("ω[(256|ψ)*{n}+Δ]"),
        lag => format!("ω[(256|ο[λ-{lag}])*{n}+Δ]"),
    };
    let mut learn = format!("{shared}+=α");
    let mut sum = shared;
    if params.history == 3 && params.class_models {
        let rows = power(12, params.precision);
        let stack = row('C', format!("ω[3]&{rows}-1|{rows}"));
        write!(sum, "+{stack}").unwrap();
        write!(learn, ",{stack}+=α").unwrap();
    }
    if params.mixer_bias {
        sum.push_str("+.14");
    }
    let rate = params.recip_learning_rate;
    write!(sum, "+ω[μ*{n}+Δ]+ω[γ*{n}+Δ]+ω[ν*{n}+Δ]").unwrap();
    write!(learn, ",ω[μ*{n}+Δ]+=α/2,ω[γ*{n}+Δ]+=α").unwrap();
    if rate != params.pair_recip_learning_rate {
        write!(learn, "*{}", ratio(rate, params.pair_recip_learning_rate)).unwrap();
    }
    write!(learn, ",ω[ν*{n}+Δ]+=α").unwrap();

    // Use the same hash + prefix expression as the prediction table.
    if params.folded_transitions() {
        let rows = power(15, params.precision);
        let slots = match params.transition_selectors.as_slice() {
            [] => &[0][..],
            slots => slots,
        };
        for (name, slot) in ['D', 'E', 'F'].into_iter().zip(slots) {
            let row = row(name, format!("ω[{slot}]+ν&{rows}-1|{rows}"));
            write!(sum, "+{row}").unwrap();
            write!(learn, ",{row}+=α").unwrap();
        }
        learn.push_str("*2");
        return (setup, sum, learn);
    }
    // The unused high bit of the prefix row selects bytes one and three.
    // Rows above 65535 depend on bytes two and three.
    let transition = format!("ω[(ν|μ<<8)*{n}+Δ]");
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
    (setup, sum, learn)
}

// Keep the three successor tables in a prefix of the prediction array.
// Each marked key has 7, 14 or 21 data bits and one leading bit.
fn successor_bits(params: &CompressionParams) -> u8 {
    if params.pair_successor {
        SUCCESSOR_BITS
    } else if params.byte_successor {
        8
    } else {
        0
    }
}

struct PredictionTable {
    init: String,
    lookup: String,
    address: String,
    cache: String,
}

// For fixed compression parameters these are the only parts of the decoder
// that can change with the memory target. Include padding in the comparison
// since it can change the spelling of the array length and hence ZIP size.
#[derive(PartialEq, Eq)]
pub(crate) struct TableLayout {
    bits: u8,
    compact: bool,
    direct: bool,
    prefix: u8,
    pub(crate) allocation: (u64, u32, u64),
}

pub(crate) fn table_layout(params: &CompressionParams, n: usize) -> TableLayout {
    layout_for_width(params, n, params.context_bits)
}

pub(crate) fn layout_for_width(params: &CompressionParams, n: usize, bits: u8) -> TableLayout {
    let cells = (n as u64) << bits;
    let compact = params.pair_successor
        && params.surprise
        && params.context_bytes_per_entry() == 2
        && (SUCCESSOR_BITS..=25).contains(&bits)
        && (n <= 32 || params.small_table(cells));
    let direct = compact || params.small_table(cells);
    // Align predictions to a whole column so the decoder can add one
    // to the column index even when successor keys use only part of it.
    let prefix = if compact { bits } else { successor_bits(params) };
    let successors = if prefix > 0 { 1u64 << prefix } else { 0 };
    let required = cells + successors + if direct { 0 } else { 64 };
    TableLayout { bits, compact, direct, prefix, allocation: params.allocation(required) }
}

// Choose when emitting the decoder. The ZIP only pays for one layout.
fn prediction_table(params: &CompressionParams, n: usize, mixer: usize, scratch: &str) -> PredictionTable {
    let TableLayout { bits, compact, direct, prefix, allocation: (mant, exp, required) } = table_layout(params, n);
    let width = params.context_bytes_per_entry();
    let mask = power(bits, params.precision);
    let hash = format!("ω[Δ]+ν&{mask}-1");

    let length = if exp > 0 {
        format!("{mant}e{exp}")
    } else if direct && prefix > 0 {
        // Without padding, both regions are multiples of the smaller power of two.
        let shift = prefix.min(bits);
        format!("{}<<{shift}", required >> shift)
    } else {
        required.to_string()
    };
    let init = |slots: usize, counter: &str| {
        let slots = rounded_contexts(slots as u64).2;
        format!("{counter}ω=new Float64Array({slots:e}),π=new Int{}Array({length})", width * 8)
    };

    if direct {
        let key = format!("{hash}|Δ<<{bits}");
        let address = if prefix == 0 {
            key
        } else if prefix >= bits {
            format!("{hash}|Δ+{}<<{bits}", 1u64 << (prefix - bits))
        } else {
            format!("({key})+{}", power(prefix, params.precision))
        };
        // Reuse the gap between pair and triple keys. A signed 16-bit
        // state and the next bit index cells 65536..196607. Wider states
        // cannot use this cache. The count keeps updated states nonzero.
        // The compact layout omits the cache to offset the ZIP cost of
        // extra collisions. Keep it for the faster low-memory settings.
        let cache = if width == 2 && params.surprise && params.pair_successor && !compact {
            format!("π[π[δ]*2+β+{}]||=", power(17, params.precision))
        } else {
            String::new()
        };
        return PredictionTable { init: init(mixer, ""), lookup: address.clone(), address, cache };
    }

    // Large tables use consecutive blocks on first access. Directory
    // entries follow the mixer, aligned to a whole column. Zero denotes
    // an unallocated block, so leave one block after the successors.
    let stride = 1 << (bits - 6);
    let first = mixer.div_ceil(stride);
    let address = format!("ω[{scratch}+{n}+Δ]");
    let lookup = format!("{address}=(ω[(δ={hash}|Δ+{first}<<{bits})>>6]||=++ζ)<<6|δ&63");
    let counter = if prefix > 0 { format!("1<<{}", prefix - 6) } else { "0".to_owned() };
    let init = init((first + n) * stride, &format!("ζ={counter},"));
    PredictionTable { init, lookup, address, cache: String::new() }
}

fn decoder(params: &CompressionParams, columns: &[Column], len: usize, quotes: &[u8]) -> (String, String) {
    let n = columns.len();
    let emit = remember_byte(params, quotes);
    let hashes = hash_columns(params, columns, quotes);
    let (setup, sum, learn) = mixer(params, n);
    let rate = params.recip_learning_rate;
    let precision = params.precision;
    let width = precision + 1;
    let shift = count_bits(params);
    let half = SCALE / 2;

    // Evaluate the prediction error before reusing α for the count.
    let update = update_count(params);
    let delta = format!("β*2*{half}-{half}-α");
    let delta = if params.surprise { format!("α={delta}") } else { delta };
    let base = match params.model_recip_base_count {
        1 => "1".to_owned(),
        2 => ".5".to_owned(),
        5 => ".2".to_owned(),
        10 => ".1".to_owned(),
        other => format!("1/{other}"),
    };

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
    // Keep the log odds and both temporary column arrays in unused
    // mixer rows. Small custom mixers leave the odds above the weights.
    let gap = 4096 * n;
    let odds = if precision == 14 && 2 * 32768 + half as usize <= gap {
        "θ*2".to_owned()
    } else {
        (n * rows + half as usize).to_string()
    };
    let scratch =
        if (384 * n..=gap - 2 * n).contains(&(1usize << width)) { "θ".to_owned() } else { (512 * n).to_string() };

    let PredictionTable { init, lookup, address, cache } =
        prediction_table(params, n, n * rows + SCALE as usize, &scratch);

    // Keep the 127 possible prefixes next to each other within a column.
    // For quotient q and remainder r, the next rANS state is
    // r + q * frequency - start. Subtracting the other frequency
    // times q and the start from the old state avoids a second modulo.
    let body = format!(
        "for(;λ<{len};{emit}){{\
        {hashes}\
        for(ν=1;ν<128;ν=2*ν|β){{\
        for(Σ=0;τ<{lower_bound};τ=τ<<6|ι.charCodeAt(ρ++)&63);{setup}\
        for(Δ=0;Δ<{n};Δ++)Σ-={save_word}({sum})*(ω[{scratch}+Δ]=(ω[(α=π[{lookup}]>>{shift})+{odds}]||=Math.atanh(α/{half})+1e9)-1e9);\
        Σ=(θ-1)/(1+Math.exp((Σ{repeat_word}+1e9)-1e9))|1,β=τ%θ<Σ,\
        τ-=(β?θ-Σ:Σ)*(!β+(τ>>{width}));\
        for(Δ=0;Δ<{n};Δ++)π[δ={address}]={cache}(α=π[δ]>>{shift})+({delta})/(({update})+{base})<<{shift}|α,\
        α=(β-Σ/θ)/{rate}*ω[{scratch}+Δ],{learn}}}}}"
    );
    (body, init)
}

pub(crate) const PAYLOAD_END: &str = "`))";

pub fn render(p: &Prepared, params: &CompressionParams, payload: &str, quotes: &[u8]) -> Result<String, String> {
    let mut result = decoder_prefix(p, params, quotes, payload.len())?;
    result.push_str(payload);
    result.push_str(PAYLOAD_END);
    Ok(result)
}

/// The payload uses safe six-bit digits. Only the decoder needs name substitution.
pub(crate) fn decoder_prefix(
    p: &Prepared,
    params: &CompressionParams,
    quotes: &[u8],
    payload_len: usize,
) -> Result<String, String> {
    params.validate()?;
    if p.abbrs.iter().any(|(_, c)| !c.is_ascii()) {
        return Err("invalid decoder abbreviation".to_owned());
    }

    let columns: Vec<_> = params.predictors().collect();
    let (mut body, init) = decoder(params, &columns, p.code.len(), quotes);
    let mut output = dictionary(p, &mut body);

    // Restore the original UTF-16 units only after expanding the dictionary.
    if p.restore_unicode {
        output.push_str(r".replace(/\0(....)/g,(_,x)=>String.fromCharCode(`0x`+x))");
    }

    let width = params.precision + 1;

    // The decoder runs in its own scope. The outer eval runs the game in
    // the page's scope, after all decoder temporaries have gone out of scope.
    // Γ is the delimiter stack, Δ indexes columns and Φ holds the triple key.
    let order = "ΓΔΦιθωπΣαβδλμνορτζγξψχ";
    // The single-letter assignment was selected by measuring ZIP sizes.
    let names = "dawhiuvernpcxtlsofmAMy";
    let quote = if quotes.is_empty() { "" } else { ",χ=0" };
    let stack = if params.class_models { ",Γ=[]" } else { "" };
    let triple = if params.pair_successor { ",Φ" } else { "" };
    let history = if params.fast_decode { ",j,b=[]" } else { "" };
    let lags = if params.lag3_pairs {
        ",ξ,ψ"
    } else if params.history == 2 {
        ",ξ"
    } else {
        ""
    };
    let script = format!(
        "eval(((ι,θ=1<<{width},{init},\
         ρ=0,τ=0,λ=0{quote},Σ{triple},Δ,ν,ο=[],μ{stack},α,γ{lags},β,δ{history})=>{{{body}return {output}}})(`"
    );

    let mut ids = [None; 128];
    for (c, id) in order.chars().zip(names.chars()) {
        ids[c as usize & 127] = Some(id);
    }
    let mut result = String::with_capacity(script.len() + payload_len + PAYLOAD_END.len());
    for c in script.chars() {
        let id = if c.is_ascii() { Some(c) } else { ids[c as usize & 127] };
        result.push(id.ok_or_else(|| format!("unbound decoder variable {c}"))?);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_decoder_expressions() {
        let hashes = |p: &CompressionParams| hash_columns(p, &p.predictors().collect::<Vec<_>>(), &[]);
        let mut params =
            CompressionParams { word_model: true, sparse_selectors: vec![0, 1, 5], ..CompressionParams::default() };
        assert!(hashes(&params).contains("`010310a0`"));
        params.sparse_selectors.push(256);
        assert!(hashes(&params).contains("`01031090a0`"));
        assert!(!hashes(&params).contains("charCodeAt"));
        params.sparse_selectors.extend([513, 1 << 30]);
        let long = hashes(&params);
        assert!(long.contains("`01031090:10O0a0`"));
        assert!(long.contains("λ+48-ν.charCodeAt()"));

        assert_eq!(quote_start(&[96, 34]), "ν%62==34&&ν");
        assert_eq!(ratio(1, 1_000_000), "0.000001");
        assert_eq!(ratio(1, 2_000_000), "5e-7");
    }

    #[test]
    fn compact_width_requires_direct_indexing() {
        // Wide compact tables stay direct up to 32 columns. More columns
        // fall back to block mapping, and the hard ceiling caps the width.
        for (columns, bits, direct) in
            [(30, 25, true), (31, 24, true), (32, 24, true), (33, 24, false), (64, 23, false), (65, 23, false)]
        {
            let mut params = CompressionParams::initial_search(2048);
            params.sparse_selectors = (0..columns - 18).collect();
            params.resolve().unwrap();
            assert_eq!(params.context_bits, bits);
            let table = prediction_table(&params, params.columns(), 0, "θ");
            assert_eq!(table.lookup == table.address, direct);

            // The cap applies to large inputs and 32-bit prediction cells too.
            for count in [63, 64] {
                for target in [32, 512, crate::MAX_MEMORY_MIB] {
                    params.model_max_count = count;
                    params.max_memory_mib = target;
                    params.context_bits = 0;
                    params.resolve().unwrap();
                    let layout = table_layout(&params, params.columns());
                    let required = ((params.columns() as u64) << layout.bits)
                        + (1 << layout.prefix)
                        + if layout.direct { 0 } else { 64 };
                    assert!(layout.allocation.2 >= required);
                    assert_eq!(layout.allocation.2 * params.context_bytes_per_entry(), params.table_bytes());
                    assert!(params.table_bytes() <= crate::params::MAX_ARRAY_BYTES);
                }
            }
        }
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
