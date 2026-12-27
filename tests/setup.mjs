import {execFileSync,spawnSync} from 'node:child_process'
import {generateKeyPairSync} from 'node:crypto'
import {existsSync,readFileSync,writeFileSync,mkdtempSync,rmSync,appendFileSync} from 'node:fs'
import {resolve,join} from 'node:path'
import {DatabaseSync} from 'node:sqlite'
import assert from 'node:assert/strict'
import {pack,trust,ext,sha} from '../tools/package.mjs'
const dir=mkdtempSync(resolve('target/qa-setup-'))
const root=join(dir,'private host'),bin=process.env.SHNIR_EXE||resolve('target',process.env.SHNIR_MODE||'debug','shnir'+ext)
const legacy=resolve(process.argv[2]||'dist/0.8.1/shnir'+ext)
const key=generateKeyPairSync('ed25519').privateKey,pub=join(dir,'trusted.pub')
const previous=join(dir,'old'),current=join(dir,'next'),bad=join(dir,'bad')
const pointer=join(root,'active.json')
const read=()=>JSON.parse(readFileSync(pointer))
const data=()=>join(root,read().current.slot,'data')
const status=(...args)=>{
  const r=spawnSync(bin,['--data-dir',root,'--json','setup','--public-key',pub,...args],{windowsHide:true,encoding:'utf8',timeout:60000})
  assert.doesNotMatch(r.stdout+r.stderr,/shn_[a-f0-9]{32,}/)
  const v=JSON.parse(r.stdout)
  assert.equal(!!v.error,r.status!==0)
  return v
}
const apply=(...args)=>{
  const plan=status(...args)
  assert.equal(plan.status,'planned',JSON.stringify(plan))
  const v=status(...args,'--approve',plan.approve)
  assert.ok(v.changed,JSON.stringify(v))
  return v
}
try{
  trust(pub,key)
  pack(previous,legacy,key,{schema:4})
  pack(current,bin,key)
  pack(bad,bin,key,{schema:999})
  const signature=readFileSync(join(current,'manifest.sig'))
  writeFileSync(join(current,'manifest.sig'),Buffer.alloc(64))
  assert.equal(status('--package',current).error.code,'untrusted_package')
  assert.ok(!existsSync(root))
  writeFileSync(join(current,'manifest.sig'),signature)
  const incompatible=['--package',previous,'--config',resolve('examples/deploy.json')]
  const attempt=status(...incompatible)
  assert.equal(status(...incompatible,'--approve',attempt.approve).error.code,'candidate_failed')
  assert.ok(!existsSync(pointer))
  const first=apply('--package',previous)
  assert.equal(first.current.version,'0.8.1')
  const oldData=data(),db=new DatabaseSync(join(oldData,'shnir.db'))
  db.exec("INSERT INTO projects(id,name) VALUES('tide','QA');INSERT INTO counters VALUES('tide','accepted',19)")
  db.close()
  const token=sha(readFileSync(join(oldData,'admin.token')))
  // Simulate an interrupted old schema with a pre-existing table conflicting with migration 4.
  const interrupted=new DatabaseSync(join(oldData,'shnir.db'))
  interrupted.exec('PRAGMA user_version=3')
  interrupted.close()
  const original=sha(readFileSync(join(oldData,'shnir.db')))
  const migration=status('--package',current)
  assert.equal(status('--package',current,'--approve',migration.approve).error.code,'candidate_failed')
  assert.equal(data(),oldData)
  assert.equal(sha(readFileSync(join(oldData,'shnir.db'))),original)
  const repaired=new DatabaseSync(join(oldData,'shnir.db'))
  repaired.exec('PRAGMA user_version=4')
  repaired.close()
  const before=sha(readFileSync(join(oldData,'shnir.db')))
  const plan=status('--package',bad)
  assert.equal(status('--package',bad,'--approve',plan.approve).error.code,'candidate_failed')
  assert.equal(data(),oldData)
  assert.equal(sha(readFileSync(join(oldData,'shnir.db'))),before)
  assert.equal(status('--package',current,'--approve',plan.approve).error.code,'stale_plan')
  const next=apply('--package',current)
  assert.equal(next.previous.slot,first.current.slot)
  assert.equal(status('--package',current).status,'unchanged')
  assert.equal(sha(readFileSync(join(data(),'admin.token'))),token)
  const newer=new DatabaseSync(join(data(),'shnir.db'))
  assert.equal(newer.prepare('SELECT total FROM counters').get().total,19)
  newer.exec("UPDATE counters SET total=20")
  newer.close()
  const rollback=['--rollback','0.8.1']
  const undo=status(...rollback)
  assert.ok(undo.plan.reconciliation_required)
  assert.equal(status(...rollback,'--approve',undo.approve).error.code,'reconcile_writes')
  const newerData=data()
  assert.ok(status(...rollback,'--approve',undo.approve,'--reconciled',undo.approve).changed)
  assert.equal(data(),oldData)
  assert.equal(status(...rollback).status,'unchanged')
  assert.equal(sha(readFileSync(join(oldData,'shnir.db'))),before)
  assert.ok(existsSync(join(newerData,'shnir.db')))
  appendFileSync(join(current,'payload','LICENSE'),'!')
  assert.equal(status('--package',current).error.code,'untrusted_package')
  console.log('Offline setup OK: 0.8.1, signed upgrade, invalid signature, modified content, failed migration, selectors, counters, reconciliation and rollback')
}finally{rmSync(dir,{recursive:true,force:true})}
