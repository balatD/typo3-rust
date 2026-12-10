//! `preg_match()` of PHP 8.3 on top of PCRE2: delimiters, modifiers, limits and warnings.

use std::ffi::c_int;
use std::ptr;

use pcre2_sys::*;

/// The compile options of PHP's pattern modifiers, or the warning `preg_match()` emits.
pub(crate) fn parse(regex: &[u8]) -> Result<(&[u8], u32), Vec<u8>> {
    let is_space = |c: u8| matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c);
    let start = regex.iter().take_while(|&&c| is_space(c)).count();
    let Some(&delimiter) = regex.get(start) else {
        return Err(b"Empty regular expression".to_vec());
    };
    if delimiter.is_ascii_alphanumeric() || delimiter == b'\\' || delimiter == 0 {
        return Err(b"Delimiter must not be alphanumeric, backslash, or NUL".to_vec());
    }
    let end_delimiter = match delimiter {
        b'(' => b')',
        b'[' => b']',
        b'{' => b'}',
        b'<' => b'>',
        other => other,
    };
    let pattern_start = start + 1;
    let mut end = pattern_start;
    let mut nesting = 1;
    while end < regex.len() {
        let c = regex[end];
        if c == b'\\' && end + 1 < regex.len() {
            end += 1;
        } else if c == end_delimiter {
            nesting -= 1;
            if delimiter == end_delimiter || nesting <= 0 {
                break;
            }
        } else if c == delimiter {
            nesting += 1;
        }
        end += 1;
    }
    if end >= regex.len() {
        let mut message = if delimiter == end_delimiter {
            b"No ending delimiter '".to_vec()
        } else {
            b"No ending matching delimiter '".to_vec()
        };
        message.push(end_delimiter);
        message.extend_from_slice(b"' found");
        return Err(message);
    }
    let mut options = 0;
    let mut eval = false;
    for &modifier in &regex[end + 1..] {
        options |= match modifier {
            b'i' => PCRE2_CASELESS,
            b'm' => PCRE2_MULTILINE,
            b'n' => PCRE2_NO_AUTO_CAPTURE,
            b's' => PCRE2_DOTALL,
            b'x' => PCRE2_EXTENDED,
            b'A' => PCRE2_ANCHORED,
            b'D' => PCRE2_DOLLAR_ENDONLY,
            b'U' => PCRE2_UNGREEDY,
            b'u' => PCRE2_UTF | PCRE2_UCP,
            b'J' => PCRE2_DUPNAMES,
            b'S' | b'X' | b' ' | b'\n' | b'\r' => 0,
            b'e' => {
                eval = true;
                0
            }
            0 => return Err(b"NUL is not a valid modifier".to_vec()),
            other => {
                let mut message = b"Unknown modifier '".to_vec();
                message.push(other);
                message.push(b'\'');
                return Err(message);
            }
        };
    }
    if eval {
        return Err(
            b"The /e modifier is no longer supported, use preg_replace_callback instead".to_vec(),
        );
    }
    Ok((&regex[pattern_start..end], options))
}

struct Compiled {
    code: *mut pcre2_code_8,
    match_data: *mut pcre2_match_data_8,
    context: *mut pcre2_match_context_8,
}

impl Drop for Compiled {
    fn drop(&mut self) {
        // SAFETY: the pointers were created by PCRE2 and are freed exactly once; null is allowed.
        unsafe {
            pcre2_match_context_free_8(self.context);
            pcre2_match_data_free_8(self.match_data);
            pcre2_code_free_8(self.code);
        }
    }
}

fn compile(pattern: &[u8], options: u32) -> Result<Compiled, Vec<u8>> {
    let mut error_code: c_int = 0;
    let mut error_offset: usize = 0;
    // SAFETY: plain FFI calls with valid buffers; the compile context is freed before returning.
    let code = unsafe {
        let context = pcre2_compile_context_create_8(ptr::null_mut());
        pcre2_set_compile_extra_options_8(context, PCRE2_EXTRA_ALLOW_LOOKAROUND_BSK);
        let code = pcre2_compile_8(
            pattern.as_ptr(),
            pattern.len(),
            options,
            &mut error_code,
            &mut error_offset,
            context,
        );
        pcre2_compile_context_free_8(context);
        code
    };
    if code.is_null() {
        let mut buffer = [0u8; 128];
        // SAFETY: the buffer length is passed along.
        let length =
            unsafe { pcre2_get_error_message_8(error_code, buffer.as_mut_ptr(), buffer.len()) };
        let length = usize::try_from(length).unwrap_or(0);
        let mut message = b"Compilation failed: ".to_vec();
        message.extend_from_slice(&buffer[..length]);
        message.extend_from_slice(format!(" at offset {error_offset}").as_bytes());
        return Err(message);
    }
    // SAFETY: `code` is a valid compiled pattern.
    unsafe {
        let context = pcre2_match_context_create_8(ptr::null_mut());
        pcre2_set_match_limit_8(context, 1_000_000);
        pcre2_set_depth_limit_8(context, 100_000);
        Ok(Compiled {
            code,
            match_data: pcre2_match_data_create_from_pattern_8(code, ptr::null_mut()),
            context,
        })
    }
}

/// `preg_match($regex, $subject)`; matching errors such as invalid UTF-8 count as no match.
/// `Err` carries the warning PHP raises for an invalid regex, without the `preg_match(): ` prefix.
pub fn preg_match(regex: &[u8], subject: &[u8]) -> Result<bool, Vec<u8>> {
    let (pattern, options) = parse(regex)?;
    let compiled = compile(pattern, options)?;
    let match_options = if options & PCRE2_UTF != 0 {
        0
    } else {
        PCRE2_NO_UTF_CHECK
    };
    // SAFETY: all pointers come from `compile()` and the subject outlives the call.
    let result = unsafe {
        pcre2_match_8(
            compiled.code,
            subject.as_ptr(),
            subject.len(),
            0,
            match_options,
            compiled.match_data,
            compiled.context,
        )
    };
    Ok(result >= 0)
}
