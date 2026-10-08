//! Cross-checks with the Python vault (scripts/compat.py): seal, unseal, fingerprint and public key.
use std::io::{Read, Write};
use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut input = Vec::new();
    std::io::stdin().read_to_end(&mut input).unwrap();
    let out: Vec<u8> = match args[1].as_str() {
        "seal" => pointman_vault::seal(&input, &args[2], args[3].parse().unwrap(), args[4] == "age").unwrap().into_bytes(),
        "unseal" => {
            let key = pointman_vault::MachineKey::load(Path::new(&args[2])).unwrap();
            pointman_vault::unseal(String::from_utf8(input).unwrap().trim(), &key, args[3].parse().unwrap()).unwrap()
        }
        "fp" => pointman_vault::fingerprint(&args[2]).unwrap().into_bytes(),
        "pub" => pointman_vault::MachineKey::load(Path::new(&args[2])).unwrap().public_key().into_bytes(),
        _ => panic!("seal | unseal | fp | pub"),
    };
    std::io::stdout().write_all(&out).unwrap();
}
