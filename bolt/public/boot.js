import init, * as bindings from './groma-app-edf93789ea705671.js';
const wasm = await init({ module_or_path: './groma-app-edf93789ea705671_bg.wasm' });


window.wasmBindings = bindings;


dispatchEvent(new CustomEvent("TrunkApplicationStarted", {detail: {wasm}}));
