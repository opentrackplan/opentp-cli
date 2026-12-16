use opentp::checks::{javascript, plugins::Plugins};
use serde_json::json;
use std::fs;

fn plugin(dir: &std::path::Path, kind: &str, name: &str, body: &str) {
    let folder = dir.join(name);
    fs::create_dir_all(&folder).unwrap();
    fs::write(
        folder.join("package.json"),
        json!({"type":kind}).to_string(),
    )
    .unwrap();
    fs::write(folder.join("index.js"), body).unwrap()
}

#[test]
fn esm_cjs_and_async_plugins() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    plugin(
        dir,
        "module",
        "check",
        "import {ok} from './test.js'; export default {name:'check', validate: async v=>({valid:ok(v),error:'not ok'})}",
    );
    fs::write(dir.join("check/test.js"), "export const ok=v=>v==='ok'").unwrap();
    plugin(
        dir,
        "module",
        "named",
        "export const named = {name:'another',validate:()=>({valid:true})}",
    );
    plugin(
        dir,
        "commonjs",
        "common",
        "module.exports={name:'common',validate: v=>({valid: v !== '',error:'empty'})}",
    );
    plugin(
        dir,
        "commonjs",
        "wrap",
        "const prefix = require('./prefix.json'); module.exports={name:'wrap',factory: p=>v=>prefix+p.left+v+p.right}",
    );
    fs::write(dir.join("wrap/prefix.json"), "\"test:\"").unwrap();
    plugin(
        dir,
        "module",
        "reverse",
        "export default {name:'reverse',factory:()=>v=>v.split('').reverse().join('')}",
    );
    plugin(
        dir,
        "commonjs",
        "count",
        "module.exports={name:'count',generate: async ({events})=>({stdout:String(events.length)})}",
    );
    plugin(
        dir,
        "module",
        "keys",
        "export default {name:'keys',generate: ({events,dictionaries,cliConfig,effective})=>({stdout:events.map(e=>e.key).join('\\n'),dict:dictionaries.get('d'),value:effective(events[0]),frozen:Object.isFrozen(cliConfig.nested)})}",
    );
    fs::create_dir(dir.join("no-index")).unwrap();
    let mut plugins = Plugins::default();
    for method in ["factory", "validate", "generate"] {
        plugins.load(method, dir).unwrap();
    }
    assert!(plugins.has("validate", "another"));
    assert_eq!(
        plugins
            .call("validate", "check", json!(["ok", true, {}]))
            .unwrap()["valid"],
        true
    );
    assert_eq!(
        plugins
            .call("validate", "check", json!(["bad", true, {}]))
            .unwrap(),
        json!({"valid":false,"error":"not ok"})
    );
    assert_eq!(
        plugins
            .call("validate", "common", json!(["", true, {}]))
            .unwrap(),
        json!({"valid":false,"error":"empty"})
    );
    assert_eq!(
        plugins
            .call("factory", "wrap", json!([{"left":"[","right":"]"},"x"]))
            .unwrap(),
        "test:[x]"
    );
    assert_eq!(
        plugins
            .call("factory", "reverse", json!([null, "abc"]))
            .unwrap(),
        "cba"
    );
    let args = json!([{"events":[{"key":"a::b"},{"key":"c::d"}],"cliConfig":{"nested":{}},"dictionaries":{"d":[1]}},[{"a":1},{}]]);
    assert_eq!(
        plugins.call("generate", "count", args.clone()).unwrap()["stdout"],
        "2"
    );
    assert_eq!(
        plugins.call("generate", "keys", args).unwrap(),
        json!({"stdout":"a::b\nc::d","dict":[1],"value":{"a":1},"frozen":true})
    );
}
#[test]
fn plugin_errors_are_isolated() {
    let temp = tempfile::tempdir().unwrap();
    plugin(temp.path(), "module", "a-broken", "export default {");
    plugin(
        temp.path(),
        "module",
        "b-good",
        "export default {name:'throws',validate:async ()=>{throw Error('lookup service unavailable')}}",
    );
    let mut plugins = Plugins::default();
    plugins.load("validate", temp.path()).unwrap();
    assert_eq!(
        plugins.call("validate", "throws", json!([])).unwrap_err(),
        "lookup service unavailable"
    );
    for method in ["validate", "factory", "generate"] {
        for path in [
            temp.path().join("missing"),
            temp.path().join("b-good").join("index.js"),
        ] {
            let err = plugins.load(method, &path).unwrap_err();
            assert!(
                err.contains("directory not found") && err.contains(&path.to_string_lossy()[..]),
                "{err}"
            );
        }
    }
}

#[test]
fn ecmascript_patterns() {
    assert!(javascript::matches(r"(?<=item-)\p{L}+$", "u", "item-ä").unwrap());
    assert!(javascript::matches(r"^(.)\1$", "u", "🐋🐋").unwrap());
    assert!(javascript::check("[", "u").is_err());
    assert_eq!(javascript::remove("[^a-z]", "a1b2c").unwrap(), "abc");
    for _ in 0..3 {
        assert!(javascript::matches("test", "g", "test").unwrap())
    }
}
#[test]
fn trusted_plugins_can_import_file_and_path_apis() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    plugin(
        dir,
        "commonjs",
        "write",
        r#"
const {join} = require("node:path")
const fs = require("node:fs")
const file = join(__dirname, "data", "..", "probe")
fs.writeFileSync(file, "тест")
module.exports = { name: "writer", validate: () => ({ valid: fs.existsSync(file) }) }
"#,
    );
    plugin(
        dir,
        "module",
        "read",
        r#"
import {readFile} from "node:fs/promises"
import path from "path"
export default { name:"reader", validate: async root => ({valid: (await readFile(path.resolve(root,"write/probe"),"utf8")) === "тест"}) }
"#,
    );
    let mut plugins = Plugins::default();
    plugins.load("validate", dir).unwrap();
    assert_eq!(fs::read_to_string(dir.join("write/probe")).unwrap(), "тест");
    for name in ["writer", "reader"] {
        assert_eq!(
            plugins.call("validate", name, json!([dir])).unwrap()["valid"],
            true
        )
    }
}
#[test]
fn awaited_timers_and_binary_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let bytes = [0, 255, 1, 128, 42, 10];
    fs::write(root.join("input"), bytes).unwrap();
    plugin(
        root,
        "module",
        "delayed",
        r#"
        import { setTimeout as wait } from "node:timers/promises"
        import { readFile,writeFile,appendFile } from "fs/promises"
        import { join } from "node:path"
        import { Buffer } from "node:buffer"
        await wait(1)
        export default {
          name:"delayed",
          async validate(dir) {
            const dead = setTimeout(()=>{throw Error("cancelled")},1)
            clearTimeout(dead)
            await new Promise(resolve=>setImmediate(resolve))
            const input=await readFile(join(dir,"input"))
            if (!Buffer.isBuffer(input)) throw Error("not a buffer")
            const file=join(dir,"out")
            await writeFile(file,input,{flag:"wx"})
            await appendFile(file,Buffer.from("🐳"))
            await wait(2)
            return {valid:new TextDecoder().decode(new TextEncoder().encode("🎵"))==="🎵"}
          },
        }
    "#,
    );
    let mut plugins = Plugins::default();
    plugins.load("validate", root).unwrap();
    assert_eq!(
        plugins.call("validate", "delayed", json!([root])).unwrap()["valid"],
        true
    );
    assert!(plugins.call("validate", "delayed", json!([root])).is_err());
    let mut expected = bytes.to_vec();
    expected.extend_from_slice("🐳".as_bytes());
    assert_eq!(fs::read(root.join("out")).unwrap(), expected);
}
