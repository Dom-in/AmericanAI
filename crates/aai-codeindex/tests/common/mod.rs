//! Fixture mini-repositories written into temporary directories.
#![allow(dead_code)]

use std::path::Path;

pub fn write(root: &Path, rel: &str, content: &str) {
    let path = root.join(rel);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create fixture dir");
    }
    std::fs::write(path, content).expect("write fixture file");
}

/// A small multi-language repository shaped like a Rust workspace with a
/// FiveM Lua resource, a .NET project, a web package, Python and PowerShell.
pub fn mini_repo(root: &Path) {
    write(
        root,
        "Cargo.toml",
        "[workspace]\nresolver = \"3\"\nmembers = [\n    \"crates/core\",\n    \"crates/bank\",\n]\n",
    );
    write(
        root,
        "crates/core/Cargo.toml",
        "[package]\nname = \"am-core\"\ndescription = \"Shared domain types for the economy\"\n",
    );
    write(
        root,
        "crates/core/src/lib.rs",
        "//! Core.\npub mod money;\n\npub struct Account {\n    pub id: u64,\n}\n\nimpl Account {\n    pub fn balance(&self) -> u64 {\n        0\n    }\n}\n\npub trait Ledger {\n    fn post(&mut self);\n}\n\npub const MAX_ACCOUNTS: usize = 10;\nfn private_helper() {}\n#[macro_export]\nmacro_rules! cents { ($x:expr) => { $x * 100 }; }\n",
    );
    write(
        root,
        "crates/core/src/money.rs",
        "pub enum Currency { Usd, Eur }\n",
    );
    write(
        root,
        "crates/bank/Cargo.toml",
        "[package]\nname = \"am-bank\"\nversion = \"0.1.0\"\n",
    );
    write(
        root,
        "crates/bank/README.md",
        "# Bank\n\nBanking service for player accounts.\n",
    );
    write(
        root,
        "crates/bank/src/main.rs",
        "fn main() {}\npub(crate) fn transfer() {}\n",
    );
    write(
        root,
        "resources/[eco]/bank/fxmanifest.lua",
        "fx_version 'cerulean'\ngame 'gta5'\ndescription 'Bank resource'\n",
    );
    write(
        root,
        "resources/[eco]/bank/server.lua",
        "local function audit(msg) end\nfunction Bank.deposit(src, amount)\nend\nRegisterNetEvent('bank:deposit', function(a) end)\nRegisterCommand('balance', function() end, false)\nexports('GetBalance', function(id) return 0 end)\n",
    );
    write(
        root,
        "services/Api/Api.csproj",
        "<Project Sdk=\"Microsoft.NET.Sdk\"><PropertyGroup><Description>Game backend API</Description></PropertyGroup></Project>\n",
    );
    write(
        root,
        "services/Api/BankController.cs",
        "namespace Api.Controllers\n{\n    public class BankController\n    {\n        public BankController() {}\n        public async Task<int> Deposit(int amount) { return amount; }\n    }\n}\n",
    );
    write(
        root,
        "web/package.json",
        "{\"name\": \"am-web\", \"description\": \"Player web panel\"}\n",
    );
    write(
        root,
        "web/src/app.ts",
        "export function renderPanel() {}\nexport class Panel {}\nexport const API_BASE = '/api';\n",
    );
    write(root, "web/index.html", "<html><body>panel</body></html>\n");
    write(root, "web/style.css", "body { color: red; }\n");
    write(
        root,
        "tools/report.py",
        "class Report:\n    def render(self):\n        pass\n\ndef main():\n    pass\n",
    );
    write(root, "scripts/build.ps1", "function Invoke-Build {\n}\n");
    // Things the index must skip.
    write(root, "target/debug/junk.rs", "pub fn in_target() {}\n");
    write(
        root,
        "web/node_modules/lib/index.js",
        "export function inNodeModules() {}\n",
    );
    write(root, ".env", "SECRET=1\n");
    std::fs::write(root.join("web/logo.png"), [0x89, b'P', b'N', b'G', 0, 0, 1]).expect("png");
    std::fs::write(root.join("crates/core/blob.txt"), b"text\0with nul").expect("blob");
}
