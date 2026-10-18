use std::error::Error;

use magic_tdx_rs::{ProfileClient, TdxHqClient};

fn main() -> Result<(), Box<dyn Error>> {
    let server = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "180.153.18.170".into());
    let code = std::env::args().nth(2).unwrap_or_else(|| "600519".into());
    let market: u8 = if code.starts_with('6') { 1 } else { 0 };
    let mut client = TdxHqClient::new();
    client.set_servers(&[("probe", server.as_str(), 7709u16)]);
    client.set_connect_timeout(10.0);
    client.connect_to_any(Some(10.0))?;
    let mut profile = ProfileClient::new(&mut client);
    let cats = profile.get_category(market, &code)?;
    println!("categories={}", cats.len());
    for c in &cats {
        println!("CAT\t{}\t{}\t{}", c.name, c.start, c.length);
    }
    for name in ["关联个股", "股东研究", "经营分析", "公司大事"] {
        match profile.get_content_by_name(market, &code, name) {
            Ok(content) => {
                println!("===== {} bytes={}", name, content.byte_length);
                println!("{}", content.summary(4000));
            }
            Err(error) => println!("===== {} ERR {}", name, error),
        }
    }
    Ok(())
}
