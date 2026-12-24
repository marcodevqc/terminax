#![no_main]
use libfuzzer_sys::fuzz_target;
use terminax_core::import::ssh_config::{Env, parse};

// Every Include reads the input again, so nesting, loops and the size budget are exercised too.
fuzz_target!(|data: &[u8]| {
    let env = Env { home: "/home/u", user: "u" };
    let _ = parse(data, &env, &mut |_, _| vec![("again".into(), data.to_vec())]);
});
