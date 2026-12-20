// Real public interfaces are compiled. Runtime probes inject isolated recorders.
import assert from "node:assert/strict"
import { copied } from "./copy.mjs"
import { writeFileSync, copyFileSync, mkdirSync, readFileSync } from "node:fs"
import { execFileSync } from "node:child_process"
import { join, resolve } from "node:path"
import { pathToFileURL } from "node:url"
const root = "tests/data/december"
const dest = resolve("tests/clients/web/build/december")
const bin = resolve(process.argv[2])
const expected = JSON.parse(readFileSync(join(root, "bindings/expected.json"), "utf8"))
const names = Object.keys(expected).filter(k => k !== "firebase")
const inputs = []
mkdirSync(dest, {recursive:true})
function generate(file, plan, args=[]) {
  const path = join(dest,file+".ts")
  const flags = ["generate", "ts", "--root", join(root,plan), "-o",path, ...args]
  for(const extra of [[],["--check"]]) execFileSync(bin,[...flags,...extra])
  inputs.push(path)
}
generate("orchard","orchard",["--target","web"])
generate("labels","labels")
for(const name of names) {
  const args=["--target","web","--cli-config",join(root,"bindings",name+".yaml"),"--taxonomy"]
  generate(name,"orchard",[...args,"area=checkout"])
  generate(name+"-auth","orchard",[...args,"area=auth"])
}
writeFileSync(join(dest, "copy.ts"), await copied(bin, "ts"))
inputs.push(join(dest,"copy.ts"))
for(const file of ["consumer.ts","sdk.ts"]) {
  const path=join(dest,file)
  copyFileSync(join("tests/clients/december",file),path)
  inputs.push(path)
}
execFileSync(process.execPath,["tests/clients/web/node_modules/typescript/bin/tsc","--strict","--module","NodeNext","--target","ES2020","--skipLibCheck","--typeRoots","tests/clients/web/node_modules/@types",...inputs],{stdio:"inherit"})
const hits=JSON.parse(execFileSync(process.execPath,[join(dest,"consumer.js")],{encoding:"utf8"}))
const copiedHits = JSON.parse(execFileSync(process.execPath,[join(dest,"copy.js")],{encoding:"utf8"}))
assert.deepEqual(copiedHits.map(x=>x.key), ["auth::login","auth::signup","auth::social","checkout::purchase","profile::save","cart::open"])
assert.equal(copiedHits[3].items[0].product_id,"example")
assert.equal(copiedHits[5].label,"Open - Panel - example")
assert.deepEqual(copiedHits[5].labels, [copiedHits[5].label])
assert.equal(copiedHits[5].item.code, "A-1")
assert.equal(hits.length,7)
assert.deepEqual(hits.slice(0,3).map(hit=>[hit.event_name,hit.auth_method]),[["login","google"],["sign_up","google"],["social_login","apple"]])
const {key,...data}=hits[3]
assert.equal(key,"checkout::purchase")
assert.deepEqual(data,{event_name:"purchase",...expected.posthog[0].args[1]})
assert.equal("preferences" in hits[4],false)
assert.deepEqual(hits[5].preferences,{locale:"en",tags:[]})
assert.deepEqual(hits[6],{key:"cart::open",event_name:"opened",label:"Open - Panel - offer",labels:["Close - Screen - menu"],item:{code:"A-001"}})
const items = [{productId:"P42",price:10,quantity:2,variant:"M"},{productId:"P43",price:5,quantity:1}]
const order={transactionId:"T1",currency:"USD",amount:25,items}
const load=file=>import(pathToFileURL(resolve(dest,file+".js")).href)
for(const name of names) {
  const calls=[]
  const method=expected[name][0].method
  const send=(...args)=>{ calls.push({method,args}) }
  const tracker=name==="ga4"?send:{[method.split(".")[1]]:send}
  const {createAnalytics} = await load(name)
  const {purchase}=createAnalytics(tracker).checkout
  purchase(order)
  assert.deepEqual(calls,expected[name],name)
  assert.equal(items[0].productId,"P42")
  calls.length=0
  assert.throws(()=>purchase({...order,items:[{...items[0], price:NaN}]}),TypeError)
  assert.equal(calls.length,0)
  purchase({...order,amount:0,items:[{productId:"P",quantity:1,price:0}]})
  const hit=calls.at(-1).args.at(-1)
  const props=hit.ecommerce??hit
  assert.equal(props.amount??props.value??props.total,0)
  const itemsSent=props.items??props.products
  assert.equal(itemsSent.length,1)
  assert.equal(itemsSent[0].price,0)
  assert.ok(!("item_variant" in itemsSent[0]) && !("variant" in itemsSent[0]))
  calls.length=0
  const auth=(await load(name+"-auth")).createAnalytics(tracker).auth
  auth.login({authMethod:"google"})
  const params={application_id:"shop",auth_method:"google"}
  const google={application_id:"shop",method:"google"}
  const args=name==="ga4"?["event","login",google]:name==="gtm"?[{event:"login",...google}]:["login",params]
  assert.deepEqual(calls,[{method,args}])
  calls.length=0
  if(name==="ga4") {
    for(const n of [199,200]) purchase({...order,items:Array(n).fill(items[0])})
    assert.equal(calls.length,2)
    calls.length=0
    for(const patch of [{items:[]},{items:Array(201).fill(items[0])},{items:[{...items[0],productId:""}]},{currency:""},{transactionId:""},{transactionId:"T".repeat(101)}]) {
      assert.throws(()=>purchase({...order,...patch}))
    }
  }
  if(name==="mixpanel") {
    assert.throws(()=>purchase({...order,items:Array(300).fill(items[0])}),RangeError)
    assert.throws(()=>purchase({...order,transactionId:"é".repeat(128)}),RangeError)
  }
  if(name==="gtm"){
    let count=0
    assert.throws(()=>createAnalytics({push(){count++;throw Error("queue")}}).checkout.purchase(order),/queue/)
    assert.equal(count,1)
  }
  assert.equal(calls.length,0)
  console.log(name,"verified")
}
console.log("Shared TypeScript API, canonical examples and six web providers passed.")
