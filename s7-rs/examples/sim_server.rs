//! Demo S7 simulator: DB1 preloaded, listening on 127.0.0.1:1102.
//!
//! `cargo run --example sim_server`

use s7_rs::{S7Server, Value};

fn main() -> s7_rs::Result<()> {
    let mut server = S7Server::bind("127.0.0.1:1102")
        .map_err(|error| s7_rs::Error::Connection(format!("could not bind simulator: {error}")))?;
    let memory = server.memory_handle();
    server.add_db(1, 1024);
    memory.write_db(1, 0, &[0x00, 0x2A, 0x12, 0x34, 0x3F, 0xC0, 0x00, 0x00]);
    memory.set_markers(vec![0; 256]);
    memory.set_inputs(vec![0; 256]);
    memory.set_outputs(vec![0; 256]);

    println!("S7 simulator listening on {}", server.local_addr().unwrap());
    println!("DB1: word[0]=0x002A, word[2]=0x1234, real[4]=1.5");

    let _ = Value::Bool(true);
    server.serve()
}
