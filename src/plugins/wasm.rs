// Sandboxed Tier 3 WebAssembly plugin runner backed by `wasmi`.
// Zero filesystem or network access; capped at 64 MiB linear memory and deterministic CPU fuel.

use wasmi::{Caller, Config, Engine, Linker, Memory, Module, Store, StoreLimits, StoreLimitsBuilder, TrapCode};

const FUEL_LIMIT: u64 = 50_000_000;
const MAX_MEMORY_BYTES: usize = 64 * 1024 * 1024;
const MAX_OUTPUT_BYTES: usize = 16 * 1024 * 1024;

pub const OUT_REPLACE: i32 = 1;
pub const OUT_INSERT: i32 = 2;
pub const OUT_TOAST_INFO: i32 = 3;
pub const OUT_TOAST_ERROR: i32 = 4;
pub const OUT_LOG: i32 = 5;
pub const OUT_SAVE_BYTES: i32 = 6;

#[derive(Default, Debug)]
pub struct WasmOutput {
    pub replace: Option<String>,
    pub insert: Option<String>,
    pub toast: Option<(String, bool)>,
    pub log: String,
    pub saved_bytes: Option<Vec<u8>>,
}

struct WasmContext {
    input: Vec<u8>,
    active_path: String,
    files: Vec<(String, Vec<u8>)>,
    output: WasmOutput,
    limits: StoreLimits,
}

fn read_memory_slice(caller: &Caller<'_, WasmContext>, ptr: i32, len: i32) -> Option<Vec<u8>> {
    let mem: Memory = caller.get_export("memory")?.into_memory()?;
    let start = usize::try_from(ptr).ok()?;
    let length = usize::try_from(len).ok()?;
    if length > MAX_OUTPUT_BYTES {
        return None;
    }
    let end = start.checked_add(length)?;
    mem.data(caller).get(start..end).map(|s| s.to_vec())
}

fn write_bytes_to_memory(caller: &mut Caller<'_, WasmContext>, src: &[u8], ptr: i32, cap: i32) -> i32 {
    if ptr == 0 && cap == 0 {
        return i32::try_from(src.len()).unwrap_or(-1);
    }
    let Some(start) = usize::try_from(ptr).ok() else { return -1 };
    let Some(cap) = usize::try_from(cap).ok() else { return -1 };
    let to_copy = src.len().min(cap);
    let Some(end) = start.checked_add(to_copy) else { return -1 };
    let Some(mem) = caller.get_export("memory").and_then(|e| e.into_memory()) else { return -1 };
    let Some(dst) = mem.data_mut(caller).get_mut(start..end) else { return -1 };
    dst.copy_from_slice(&src[..to_copy]);
    i32::try_from(to_copy).unwrap_or(-1)
}

/// Runs a sandboxed `.wasm` plugin against an in-memory snapshot of the active editor buffer and
/// read-only project text files.
pub fn run_wasm(wasm_bytes: &[u8], active_path: &str, input: &str, files: Vec<(String, Vec<u8>)>) -> Result<WasmOutput, String> {
    let mut config = Config::default();
    config.consume_fuel(true);
    let engine = Engine::new(&config);
    let module = Module::new(&engine, wasm_bytes).map_err(|_| t!("This plugin WebAssembly file is invalid.").to_owned())?;

    let limits = StoreLimitsBuilder::new().memory_size(MAX_MEMORY_BYTES).memories(2).tables(2).instances(2).build();
    let ctx =
        WasmContext { input: input.as_bytes().to_vec(), active_path: active_path.to_owned(), files, output: WasmOutput::default(), limits };
    let mut store = Store::new(&engine, ctx);
    store.limiter(|state| &mut state.limits);
    store.set_fuel(FUEL_LIMIT).map_err(|_| t!("Could not start the plugin sandbox.").to_owned())?;

    let mut linker = Linker::<WasmContext>::new(&engine);
    linker
        .func_wrap("rustytex", "host_input_len", |caller: Caller<'_, WasmContext>| {
            i32::try_from(caller.data().input.len()).unwrap_or(i32::MAX)
        })
        .map_err(|e| e.to_string())?;
    linker
        .func_wrap("rustytex", "host_read_input", |mut caller: Caller<'_, WasmContext>, ptr: i32, cap: i32| {
            let bytes = caller.data().input.clone();
            write_bytes_to_memory(&mut caller, &bytes, ptr, cap)
        })
        .map_err(|e| e.to_string())?;
    linker
        .func_wrap("rustytex", "host_active_path_len", |caller: Caller<'_, WasmContext>| {
            i32::try_from(caller.data().active_path.len()).unwrap_or(i32::MAX)
        })
        .map_err(|e| e.to_string())?;
    linker
        .func_wrap("rustytex", "host_read_active_path", |mut caller: Caller<'_, WasmContext>, ptr: i32, cap: i32| {
            let bytes = caller.data().active_path.as_bytes().to_vec();
            write_bytes_to_memory(&mut caller, &bytes, ptr, cap)
        })
        .map_err(|e| e.to_string())?;
    linker
        .func_wrap("rustytex", "host_file_count", |caller: Caller<'_, WasmContext>| {
            i32::try_from(caller.data().files.len()).unwrap_or(i32::MAX)
        })
        .map_err(|e| e.to_string())?;
    linker
        .func_wrap("rustytex", "host_file_path", |mut caller: Caller<'_, WasmContext>, index: i32, ptr: i32, cap: i32| {
            let Ok(idx) = usize::try_from(index) else { return -1 };
            let Some(bytes) = caller.data().files.get(idx).map(|(p, _)| p.as_bytes().to_vec()) else { return -1 };
            write_bytes_to_memory(&mut caller, &bytes, ptr, cap)
        })
        .map_err(|e| e.to_string())?;
    linker
        .func_wrap("rustytex", "host_read_file", |mut caller: Caller<'_, WasmContext>, index: i32, ptr: i32, cap: i32| {
            let Ok(idx) = usize::try_from(index) else { return -1 };
            let Some(bytes) = caller.data().files.get(idx).map(|(_, b)| b.clone()) else { return -1 };
            write_bytes_to_memory(&mut caller, &bytes, ptr, cap)
        })
        .map_err(|e| e.to_string())?;
    linker
        .func_wrap("rustytex", "host_output", |mut caller: Caller<'_, WasmContext>, kind: i32, ptr: i32, len: i32| {
            let Some(bytes) = read_memory_slice(&caller, ptr, len) else { return -1 };
            let out = &mut caller.data_mut().output;
            match kind {
                OUT_REPLACE => out.replace = Some(String::from_utf8_lossy(&bytes).into_owned()),
                OUT_INSERT => out.insert = Some(String::from_utf8_lossy(&bytes).into_owned()),
                OUT_TOAST_INFO => out.toast = Some((String::from_utf8_lossy(&bytes).into_owned(), false)),
                OUT_TOAST_ERROR => out.toast = Some((String::from_utf8_lossy(&bytes).into_owned(), true)),
                OUT_LOG => {
                    if !out.log.is_empty() && !out.log.ends_with('\n') {
                        out.log.push('\n');
                    }
                    out.log.push_str(&String::from_utf8_lossy(&bytes));
                }
                OUT_SAVE_BYTES => out.saved_bytes = Some(bytes),
                _ => return -1,
            }
            0
        })
        .map_err(|e| e.to_string())?;

    let instance =
        linker.instantiate_and_start(&mut store, &module).map_err(|e| t!("Could not load the plugin: {detail}", detail = e.to_string()))?;
    let run = instance.get_typed_func::<(), i32>(&store, "run").map_err(|_| t!("This plugin does not have a run function.").to_owned())?;
    let code = run.call(&mut store, ()).map_err(|e| {
        if e.as_trap_code() == Some(TrapCode::OutOfFuel) {
            t!("The plugin took too long and was stopped.").to_owned()
        } else {
            t!("The plugin stopped with an error: {detail}", detail = e.to_string())
        }
    })?;
    let output = store.into_data().output;
    if code != 0 {
        let msg = output.toast.map(|(m, _)| m).unwrap_or_else(|| t!("The plugin reported an error.").to_owned());
        return Err(msg);
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BIBTEX_WASM: &[u8] = include_bytes!("../../assets/plugins/bibtex-clean/plugin.wasm");

    #[test]
    fn bibtex_plugin_formats_sorts_and_flags_duplicates() {
        let messy = "@ARTICLE{zhao2024,\nTITLE=\"Deep Stuff\",\nauthor = {Zhao, Li}\n}\n\n@book{adams2020, title={Guide}, year=2020}\n@article{Zhao2024, title={Dup}}\n";
        let out = run_wasm(BIBTEX_WASM, "refs.bib", messy, vec![]).unwrap();
        let formatted = out.replace.expect("should return formatted bibtex");
        let pos_adams = formatted.find("@book{adams2020,").unwrap();
        let pos_zhao = formatted.find("@article{zhao2024,").unwrap();
        assert!(pos_adams < pos_zhao, "{formatted}");
        assert!(formatted.contains("  title = {Deep Stuff},\n"), "{formatted}");
        assert!(formatted.contains("  author = {Zhao, Li},\n"), "{formatted}");
        let (toast, is_err) = out.toast.unwrap();
        assert!(is_err && toast.contains("duplicate"), "{toast}");
        assert!(out.log.contains("Zhao2024"), "{}", out.log);
    }

    #[test]
    fn bibtex_plugin_checks_project_citations_across_files() {
        let files = vec![
            ("main.tex".to_owned(), b"\\cite{known2024, missing2025}".to_vec()),
            ("refs.bib".to_owned(), b"@article{known2024, title={Known}}\n".to_vec()),
        ];
        let out = run_wasm(BIBTEX_WASM, "main.tex", "\\cite{known2024, missing2025}", files).unwrap();
        assert!(out.replace.is_none());
        let (toast, is_err) = out.toast.unwrap();
        assert!(is_err && toast.contains("1 undefined"), "{toast}");
        assert!(out.log.contains("missing2025"), "{}", out.log);
    }

    #[test]
    fn stops_infinite_loop_on_out_of_fuel() {
        // (module (func (export "run") (result i32) (loop br 0) (i32.const 0)))
        let wasm = [
            0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, 0x01, 0x05, 0x01, 0x60, 0x00, 0x01, 0x7f, 0x03, 0x02, 0x01, 0x00, 0x07, 0x07,
            0x01, 0x03, b'r', b'u', b'n', 0x00, 0x00, 0x0a, 0x0b, 0x01, 0x09, 0x00, 0x03, 0x40, 0x0c, 0x00, 0x0b, 0x41, 0x00, 0x0b,
        ];
        let err = run_wasm(&wasm, "main.tex", "", vec![]).unwrap_err();
        assert!(err.contains("too long"), "{err}");
    }

    #[test]
    fn blocks_memory_above_cap() {
        // Declares minimum memory of 1025 pages (64 MiB + 64 KiB).
        let wasm = [
            0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, 0x01, 0x05, 0x01, 0x60, 0x00, 0x01, 0x7f, 0x03, 0x02, 0x01, 0x00, 0x05, 0x05,
            0x01, 0x00, 0x81, 0x08, 0x07, 0x07, 0x01, 0x03, b'r', b'u', b'n', 0x00, 0x00, 0x0a, 0x06, 0x01, 0x04, 0x00, 0x41, 0x00, 0x0b,
        ];
        assert!(run_wasm(&wasm, "main.tex", "", vec![]).is_err());
    }
}
