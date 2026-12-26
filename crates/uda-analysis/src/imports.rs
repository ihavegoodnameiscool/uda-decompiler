//! Fixed scalar prototypes for selected Darwin and ELF imports. Match the library
//! ordinal as well as the external spelling. No guessing from local labels.
use super::*;
use ssa::Type::{self, *};
const PTR: Type = Pointer { access_bits: None };
const SIZE: Type = Unsigned(64);
const INT: Type = Signed(32);

#[derive(Clone, Debug, Serialize)]
pub struct KnownSignature {
    pub symbol: String,
    pub library: String,
    pub parameters: &'static [Type],
    pub result: Type,
    pub variadic: bool,
}
impl KnownSignature {
    pub(crate) fn tlv() -> Self {
        Self {
            symbol: "tlv_descriptor.thunk".into(),
            library: "Darwin TLS".into(),
            parameters: &[PTR],
            result: PTR,
            variadic: false,
        }
    }
    pub(crate) fn display_name(&self) -> &str {
        if self.library == "libstdc++.so.6" {
            match self.symbol.as_str() {
                "_ZNKSt7__cxx1112basic_stringIcSt11char_traitsIcESaIcEE5emptyEv" => {
                    "std_cxx11_string_empty"
                }
                "_ZNKSt7__cxx1112basic_stringIcSt11char_traitsIcESaIcEE4sizeEv" => {
                    "std_cxx11_string_size"
                }
                "_ZNKSs5emptyEv" => "std_string_empty",
                "_ZNKSs4sizeEv" => "std_string_size",
                "_ZdlPv" => "operator_delete",
                "_ZdaPv" => "operator_delete_array",
                "_ZdlPvm" => "operator_delete_sized",
                "_ZdaPvm" => "operator_delete_array_sized",
                "_Znwm" => "operator_new",
                "_Znam" => "operator_new_array",
                _ => self.symbol.as_str(),
            }
        } else if self.library == "libc.so.6" {
            // ELF has no Mach-O underscore prefix. _exit and exit differ.
            &self.symbol
        } else {
            self.symbol.strip_prefix('_').unwrap_or(&self.symbol)
        }
    }

    fn lookup(import: &uda_core::Import) -> Option<Self> {
        let library = import.library.as_deref()?;
        if library == "libc.so.6" {
            let (parameters, result): (&'static [Type], Type) = match import.name.as_str() {
                "__stack_chk_fail" | "abort" => (&[], Never),
                "exit" | "_exit" | "_Exit" => (&[INT], Never),
                "__assert_fail" => (&[PTR, PTR, Unsigned(32), PTR], Never),
                "__errno_location" => (&[], PTR),
                "dcgettext" => (&[PTR, PTR, INT], PTR),
                "dgettext" | "bindtextdomain" => (&[PTR, PTR], PTR),
                "gettext" | "textdomain" | "ctime" => (&[PTR], PTR),
                "setlocale" | "fdopen" | "signal" => (&[INT, PTR], PTR),
                "getopt_long" => (&[INT, PTR, PTR, PTR, PTR], INT),
                "fork" | "getpid" => (&[], INT),
                "alarm" | "sleep" => (&[Unsigned(32)], Unsigned(32)),
                "stat" | "lstat" | "fputs_unlocked" => (&[PTR, PTR], INT),
                "fstat" => (&[INT, PTR], INT),
                "pipe" | "wait" | "sigemptyset" | "fileno" | "ferror_unlocked" => (&[PTR], INT),
                "perror" => (&[PTR], Void),
                "time" => (&[PTR], Signed(64)),
                "openlog" => (&[PTR, INT, INT], Void),
                "dup2" => (&[INT, INT], INT),
                "gethostname" => (&[PTR, SIZE], INT),
                "sigaction" => (&[INT, PTR, PTR], INT),
                "access" => (&[PTR, INT], INT),
                "socket" => (&[INT, INT, INT], INT),
                "connect" => (&[INT, PTR, Unsigned(32)], INT),
                "setsockopt" => (&[INT, INT, INT, PTR, Unsigned(32)], INT),
                "select" => (&[INT, PTR, PTR, PTR, PTR], INT),
                "strncat" => (&[PTR, PTR, SIZE], PTR),
                "__printf_chk" => (&[INT, PTR], INT),
                "__fprintf_chk" => (&[PTR, INT, PTR], INT),
                "__snprintf_chk" => (&[PTR, SIZE, INT, SIZE, PTR], INT),
                "error" => (&[INT, INT, PTR], Void),
                "open" => (&[PTR, INT], INT),
                "strtol" | "strtoll" => (&[PTR, PTR, INT], Signed(64)),
                "strtoul" | "strtoull" => (&[PTR, PTR, INT], SIZE),
                "strspn" | "strcspn" => (&[PTR, PTR], SIZE),
                "strpbrk" | "strcasestr" => (&[PTR, PTR], PTR),
                "strndup" => (&[PTR, SIZE], PTR),
                "bzero" | "explicit_bzero" => (&[PTR, SIZE], Void),
                "fseek" | "fseeko" | "fseeko64" => (&[PTR, Signed(64), INT], INT),
                "ftell" | "ftello" | "ftello64" => (&[PTR], Signed(64)),
                "fgets" => (&[PTR, INT, PTR], PTR),
                "sscanf" | "__isoc99_sscanf" | "fscanf" | "__isoc99_fscanf" => (&[PTR, PTR], INT),
                "free" => (&[PTR], Void),
                "malloc" => (&[SIZE], PTR),
                "calloc" => (&[SIZE, SIZE], PTR),
                "realloc" => (&[PTR, SIZE], PTR),
                "memcpy" | "memmove" | "strncpy" | "stpncpy" => (&[PTR, PTR, SIZE], PTR),
                "memset" | "memchr" => (&[PTR, INT, SIZE], PTR),
                "strlen" => (&[PTR], SIZE),
                "strnlen" => (&[PTR, SIZE], SIZE),
                "strcmp" | "strcasecmp" | "fputs" => (&[PTR, PTR], INT),
                "strncmp" | "memcmp" | "strncasecmp" => (&[PTR, PTR, SIZE], INT),
                "puts" | "fclose" | "fflush" | "ferror" | "feof" | "fgetc" | "atoi" => {
                    (&[PTR], INT)
                }
                "strdup" | "getenv" => (&[PTR], PTR),
                "strcpy" | "stpcpy" | "strstr" | "strcat" | "fopen" => (&[PTR, PTR], PTR),
                "strchr" | "strrchr" => (&[PTR, INT], PTR),
                "read" | "write" => (&[INT, PTR, SIZE], Signed(64)),
                "fread" | "fwrite" => (&[PTR, SIZE, SIZE, PTR], SIZE),
                "close" | "putchar" | "isatty" => (&[INT], INT),
                "fputc" | "putc" | "ungetc" => (&[INT, PTR], INT),
                "strerror" => (&[INT], PTR),
                "printf" => (&[PTR], INT),
                "fprintf" | "sprintf" => (&[PTR, PTR], INT),
                "snprintf" => (&[PTR, SIZE, PTR], INT),
                _ => return None,
            };
            return Some(Self {
                symbol: import.name.clone(),
                library: library.into(),
                parameters,
                result,
                variadic: matches!(
                    import.name.as_str(),
                    "sscanf"
                        | "__isoc99_sscanf"
                        | "fscanf"
                        | "__isoc99_fscanf"
                        | "printf"
                        | "fprintf"
                        | "sprintf"
                        | "snprintf"
                        | "__printf_chk"
                        | "__fprintf_chk"
                        | "__snprintf_chk"
                        | "error"
                        | "open"
                ),
            });
        }
        if library == "libstdc++.so.6" {
            let (parameters, result): (&'static [Type], Type) = match import.name.as_str() {
                "_Znwm" | "_Znam" => (&[SIZE], PTR),
                "_ZdlPv" | "_ZdaPv" => (&[PTR], Void),
                "_ZdlPvm" | "_ZdaPvm" => (&[PTR, SIZE], Void),
                "_ZNKSt7__cxx1112basic_stringIcSt11char_traitsIcESaIcEE5emptyEv"
                | "_ZNKSs5emptyEv" => (&[PTR], Bool),
                "_ZNKSt7__cxx1112basic_stringIcSt11char_traitsIcESaIcEE4sizeEv"
                | "_ZNKSs4sizeEv" => (&[PTR], SIZE),
                "_ZSt20__throw_length_errorPKc" | "_ZSt20__throw_out_of_rangePKc" => {
                    (&[PTR], Never)
                }
                "_ZSt17__throw_bad_allocv" | "_ZSt28__throw_bad_array_new_lengthv" => (&[], Never),
                _ => return None,
            };
            return Some(Self {
                symbol: import.name.clone(),
                library: library.into(),
                parameters,
                result,
                variadic: false,
            });
        }
        if library == "/usr/lib/libc++.1.dylib" {
            let (parameters, result): (&'static [Type], Type) = match import.name.as_str() {
                "__Znwm" | "__Znam" => (&[SIZE], PTR),
                "__ZdlPv" | "__ZdaPv" => (&[PTR], Void),
                "__ZdlPvm" | "__ZdaPvm" => (&[PTR, SIZE], Void),
                _ => return None,
            };
            return Some(Self {
                symbol: import.name.clone(),
                library: library.into(),
                parameters,
                result,
                variadic: false,
            });
        }
        if !matches!(
            library,
            "/usr/lib/libSystem.B.dylib" | "/usr/lib/libSystem.dylib"
        ) {
            return None;
        }
        let name = import.name.strip_prefix('_')?;
        let (params, result): (&'static [Type], Type) = match name {
            // Only the fixed 64-bit Darwin interfaces. Symbol and dylib
            // identity are both checked above, including leading underscores.
            "sigaction" => (&[INT, PTR, PTR], INT),
            "sigaltstack" | "pthread_threadid_np" => (&[PTR, PTR], INT),
            "signal" => (&[INT, PTR], PTR),
            "dispatch_semaphore_create" => (&[Signed(64)], PTR),
            "dispatch_semaphore_signal" => (&[PTR], Signed(64)),
            "dispatch_semaphore_wait" => (&[PTR, SIZE], Signed(64)),
            "pthread_get_stackaddr_np" => (&[PTR], PTR),
            "pthread_get_stacksize_np" => (&[PTR], SIZE),
            "pthread_mutexattr_settype" => (&[PTR, INT], INT),
            "pthread_setname_np" | "_Unwind_RaiseException" => (&[PTR], INT),
            "readdir_r" => (&[PTR, PTR, PTR], INT),
            "strerror_r" => (&[INT, PTR, SIZE], INT),
            "_dyld_image_count" => (&[], Unsigned(32)),
            "_dyld_get_image_name" | "_dyld_get_image_header" => (&[Unsigned(32)], PTR),
            "_dyld_get_image_vmaddr_slide" => (&[Unsigned(32)], Signed(64)),
            "_tlv_atexit" => (&[PTR, PTR], Void),
            "_Unwind_GetIPInfo" => (&[PTR, PTR], SIZE),
            "abort" => (&[], Never),
            "exit" | "_exit" | "_Exit" => (&[INT], Never),
            "_Unwind_Resume" => (&[PTR], Never),
            "_Unwind_DeleteException" | "free" | "dispatch_release" => (&[PTR], Void),
            "_Unwind_GetIP"
            | "_Unwind_GetDataRelBase"
            | "_Unwind_GetTextRelBase"
            | "_Unwind_GetRegionStart" => (&[PTR], SIZE),
            "_Unwind_SetIP" => (&[PTR, SIZE], Void),
            "_Unwind_SetGR" => (&[PTR, INT, SIZE], Void),
            "_Unwind_Backtrace" => (&[PTR, PTR], INT),
            "_Unwind_GetLanguageSpecificData" | "getenv" | "opendir" => (&[PTR], PTR),
            "malloc" => (&[SIZE], PTR),
            "calloc" => (&[SIZE, SIZE], PTR),
            "realloc" => (&[PTR, SIZE], PTR),
            "posix_memalign" => (&[PTR, SIZE, SIZE], INT),
            "strlen" => (&[PTR], SIZE),
            "strnlen" => (&[PTR, SIZE], SIZE),
            "memcmp" | "strncmp" => (&[PTR, PTR, SIZE], INT),
            "strcmp" | "pthread_mutex_init" => (&[PTR, PTR], INT),
            "memcpy" | "memmove" | "strncpy" => (&[PTR, PTR, SIZE], PTR),
            "memset" => (&[PTR, INT, SIZE], PTR),
            "bzero" => (&[PTR, SIZE], Void),
            "puts"
            | "closedir"
            | "dirfd"
            | "pthread_mutex_destroy"
            | "pthread_mutex_lock"
            | "pthread_mutex_unlock"
            | "pthread_mutex_trylock"
            | "pthread_mutexattr_destroy"
            | "pthread_mutexattr_init" => (&[PTR], INT),
            "printf" => (&[PTR], INT),
            "fprintf" | "sprintf" => (&[PTR, PTR], INT),
            "snprintf" => (&[PTR, SIZE, PTR], INT),
            "write" | "read" => (&[INT, PTR, SIZE], Signed(64)),
            "writev" | "readv" => (&[INT, PTR, INT], Signed(64)),
            "close" | "dup" => (&[INT], INT),
            "fstat" => (&[INT, PTR], INT),
            "getcwd" => (&[PTR, SIZE], PTR),
            "munmap" => (&[PTR, SIZE], INT),
            "mprotect" => (&[PTR, SIZE, INT], INT),
            "mmap" => (&[PTR, SIZE, INT, INT, INT, Signed(64)], PTR),
            "open" => (&[PTR, INT], INT),
            "fcntl" => (&[INT, INT], INT),
            "__error" | "pthread_self" => (&[], PTR),
            "pause" => (&[], INT),
            "sysconf" => (&[INT], Signed(64)),
            _ => return None,
        };
        Some(Self {
            symbol: import.name.clone(),
            library: library.into(),
            parameters: params,
            result,
            variadic: matches!(
                name,
                "printf" | "fprintf" | "sprintf" | "snprintf" | "open" | "fcntl"
            ),
        })
    }
}
impl Session<'_, '_> {
    pub(crate) fn known_signature(&self, address: u64) -> Option<KnownSignature> {
        if let Some(import) = self.imports.get(&address) {
            return KnownSignature::lookup(import);
        }
        // These compiler entry points have scalar ABI arguments. Do not
        // infer arbitrary Rust layouts or parameter counts from demangling.
        let function = self.names.get(&address)?;
        let (parameters, result): (&'static [Type], Type) = match function.name.as_str() {
            "__rustc::rust_begin_unwind" => (&[PTR], Never),
            "__rustc::__rust_alloc_error_handler" => (&[SIZE, SIZE], Never),
            "__rustc::__rust_alloc" | "__rustc::__rust_alloc_zeroed" => (&[SIZE, SIZE], PTR),
            "__rustc::__rust_dealloc" => (&[PTR, SIZE, SIZE], Void),
            "__rustc::__rust_realloc" => (&[PTR, SIZE, SIZE, SIZE], PTR),
            _ => return None,
        };
        let raw = function.symbol.as_ref()?;
        rustc_demangle::try_demangle(raw).ok()?;
        Some(KnownSignature {
            symbol: raw.clone(),
            library: "Rust runtime".into(),
            parameters,
            result,
            variadic: false,
        })
    }
}

impl Session<'_, '_> {
    /// Rust symbol contracts are only applied to exact compiler-mangled
    /// standard-library paths. Never match substrings like "panic".
    pub(crate) fn no_return(&self, addr: u64) -> bool {
        if let Some(import) = self.imports.get(&addr) {
            return KnownSignature::lookup(import).is_some_and(|s| s.result == Never);
        }
        let Some(f) = self.names.get(&addr) else {
            return false;
        };
        matches!(
            f.name.as_str(),
            "core::panicking::panic_fmt"
                | "core::panicking::panic"
                | "core::panicking::panic_bounds_check"
                | "core::panicking::panic_cannot_unwind"
                | "core::panicking::panic_nounwind"
                | "core::panicking::panic_nounwind_fmt"
                | "core::panicking::panic_nounwind_nobacktrace"
                | "core::option::unwrap_failed"
                | "core::result::unwrap_failed"
                | "core::slice::index::slice_index_fail"
                | "core::str::slice_error_fail"
                | "alloc::alloc::handle_alloc_error"
                | "alloc::raw_vec::handle_error"
                | "alloc::raw_vec::capacity_overflow"
                | "std::process::abort"
                | "__rustc::rust_begin_unwind"
                | "__rustc::__rust_alloc_error_handler"
        ) && f
            .symbol
            .as_ref()
            .is_some_and(|raw| rustc_demangle::try_demangle(raw).is_ok())
    }
}

impl Function {
    pub(crate) fn is_drop_glue(&self) -> bool {
        self.name.starts_with("core::ptr::drop_glue::<")
            && self.name.ends_with('>')
            && self
                .symbol
                .as_ref()
                .is_some_and(|s| rustc_demangle::try_demangle(s).is_ok())
    }

    /// Narrow Rust library hints require both a real mangled symbol and
    /// the expected observed integer-register reads. Never apply to an
    /// arbitrary implementation of Display or to a different ABI layout.
    pub(crate) fn formatting_hint(&self, abi: Abi, observed: u16) -> Option<KnownSignature> {
        if !matches!(abi, Abi::Arm64 | Abi::SysV) || observed != 0b111 {
            return None;
        }
        let parameters: &'static [Type] = match self.name.as_str() {
            "<str as core::fmt::Display>::fmt" => &[PTR, SIZE, PTR],
            "<core::fmt::Formatter>::write_str" | "<core::fmt::Formatter>::pad" => {
                &[PTR, PTR, SIZE]
            }
            _ => return None,
        };
        let symbol = self.symbol.as_ref()?;
        rustc_demangle::try_demangle(symbol).ok()?;
        Some(KnownSignature {
            symbol: symbol.clone(),
            library: "Rust fmt (inferred)".into(),
            parameters,
            result: Unknown,
            variadic: false,
        })
    }
}

#[cfg(test)]
mod checked_imports {
    use super::*;
    #[test]
    fn library_is_required_for_external_contracts() {
        let mut i = uda_core::Import {
            address: 32,
            name: "_ZdlPv".into(),
            library: None,
            size: 16,
        };
        assert!(KnownSignature::lookup(&i).is_none());
        i.library = Some("libstdc++.so.6".into());
        let p = KnownSignature::lookup(&i).unwrap();
        assert_eq!(p.result, Void);
        assert_eq!(p.parameters, &[PTR]);
        i.name = "ungetc".into();
        assert!(KnownSignature::lookup(&i).is_none());
        i.library = Some("libc.so.6".into());
        assert_eq!(KnownSignature::lookup(&i).unwrap().parameters, &[INT, PTR]);
        for name in ["exit", "_exit", "__errno_location"] {
            i.name = name.into();
            assert_eq!(KnownSignature::lookup(&i).unwrap().display_name(), name);
        }
    }
}

// Unlike printf, every consuming scanf conversion takes a pointer, even
// for floating-point input. Reject positional and implementation extensions.
fn scan_pointers(format: &str) -> Option<usize> {
    let mut input = format.bytes().peekable();
    let mut count = 0;
    while let Some(c) = input.next() {
        if c != b'%' || input.next_if_eq(&b'%').is_some() {
            continue;
        }
        let suppressed = input.next_if_eq(&b'*').is_some();
        if input.peek() == Some(&b'0') {
            return None;
        }
        while input.next_if(u8::is_ascii_digit).is_some() {}
        let len = input.next_if(|c| b"hljztL".contains(c));
        let doubled = matches!(len, Some(b'l' | b'h')) && input.next_if_eq(&len?).is_some();
        match input.next()? {
            b'i' | b'd' | b'o' | b'x' | b'X' | b'u' if len != Some(b'L') => (),
            b'f' | b'F' | b'a' | b'A' | b'e' | b'E' | b'g' | b'G'
                if !doubled && matches!(len, None | Some(b'l' | b'L')) =>
            {
                ()
            }
            b'p' if len.is_none() => (),
            b's' | b'c' if !doubled && matches!(len, None | Some(b'l')) => (),
            _ => return None,
        }
        count += usize::from(!suppressed);
    }
    Some(count)
}

pub(crate) const SCAN_DESTINATIONS: &str =
    "literal input format and matching destination registers";

impl CallInputs {
    pub(super) fn scan_candidate(&self) -> bool {
        self.partial_reason == Some("variadic arguments")
            && self.prototype.as_ref().is_some_and(|sig| {
                sig.library == "libc.so.6"
                    && sig.variadic
                    && matches!(
                        sig.symbol.as_str(),
                        "sscanf" | "__isoc99_sscanf" | "fscanf" | "__isoc99_fscanf"
                    )
            })
    }

    pub(super) fn check_scan_operands(&mut self, abi: Abi, image: &uda_core::Image<'_>) {
        if !self.scan_candidate() {
            return;
        }
        let Some(args) = &mut self.arguments else {
            return;
        };
        if !matches!(abi, Abi::SysV | Abi::Arm64)
            || args.len() != 2
            || !self.stack_arguments.is_empty()
            || !self.branch_literals.is_empty()
            || self.fixed_stack_slots != 0
        {
            return;
        }
        let Some(fmt) = &args[1].literal else { return };
        if fmt.wide
            || image
                .constant_data(fmt.address, fmt.text.len() + 1)
                .is_none()
            || args[1].value != Some(fmt.address)
            || !matches!(args[1].sources.as_slice(), [Source::Write(_)])
        {
            return;
        }
        let Some(n) = scan_pointers(&fmt.text) else {
            return;
        };
        let Some(regs) = abi.args().get(2..2 + n) else {
            return;
        };
        if self.possible.len() != n
            || !self.possible.iter().zip(regs).all(|(a, r)| {
                a.register == *r
                    && matches!(
                        a.sources.as_slice(),
                        [Source::Write(_) | Source::CallResult(_)]
                    )
            })
        {
            return;
        }
        args.append(&mut self.possible);
        self.partial = false;
        self.partial_reason = None;
        self.site_evidence = Some(SCAN_DESTINATIONS);
    }
}

#[test]
fn scan_destinations_only_count_unsuppressed_conversions() {
    assert_eq!(scan_pointers("%%%*3d %lf %hhu %llx %s"), Some(4));
    assert_eq!(scan_pointers("value=%f"), Some(1));
    for invalid in ["%2$d", "%llf", "%n", "%", "%[a-z]", "%ms", "%hhp"] {
        assert_eq!(scan_pointers(invalid), None);
    }
}
