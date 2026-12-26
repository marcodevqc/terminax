#![no_main]
use libfuzzer_sys::fuzz_target;

// The RFB decoder (M7-06): every encoding, resizes and clipboard text from a hostile server.
fuzz_target!(|data: &[u8]| {
    terminax_core::vnc::fuzz_server_messages(data);
});
