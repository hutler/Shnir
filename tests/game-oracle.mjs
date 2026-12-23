// T096. Local, deterministic evidence checks independent of a language model.
import assert from 'node:assert/strict'

export async function checkGameEvidence({read,issue_id,proposal_id,base,target}){
  const filters={project_id:'tide',build_id:'a',environment:'game',channel:'qa',origin:'session',source:'trusted'}
  const groups=await read('get_hardware_groups',filters)
  assert.equal(groups.interpretation,'association_only')
  assert.equal(groups.cohort.build_id,'a')
  assert.equal(groups.items.length,2)
  assert(!('outcome' in groups))
  assert(!('regressions' in groups))
  assert.doesNotMatch(JSON.stringify(groups),/intel-arc|3141|session_id|event_id|issue_id/)
  for(const item of groups.items){
    assert.equal(item.peak_vram_mib,null)
    assert.equal(item.peak_ram_mib,1024)
    assert.deepEqual(item.frame_summary.p95,{above_ms:12,through_ms:16})
    assert.equal(item.crashed,1)
  }
  const hidden=await read('get_hardware_groups',{...filters,gpu:'intel-arc'})
  assert.deepEqual(hidden.items,[])
  assert.equal(hidden.truncated,false)
  // b has a different crash, c reproduces this issue, d has only half the outcomes.
  for(const [build_id,expected] of [['b','not_observed'],['c','reproduced'],['d','inconclusive']]){
    const result=await read('verify_fix',{
      project_id:'tide',base_build_id:'a',build_id,channel:'qa',issue_id,proposal_id
    })
    assert.equal(result.outcome,expected)
    assert.equal(result.proposal_id,proposal_id)
    assert.equal(result.baseline_sources[0].commit,base)
    assert.equal(result.baseline_ci.run_id,'ra')
    assert.equal(result.sources[0].commit,target)
    assert.equal(result.ci.run_id,'r'+build_id)
    assert.equal(result.ci.attempt_id,'a1')
    const baseline=await read('get_event',{project_id:'tide',event_id:result.baseline_event_id})
    assert.equal(baseline.issue_id,issue_id)
    assert.equal(baseline.build_id,'a')
    if(expected==='reproduced'){
      const event=await read('get_event',{project_id:'tide',event_id:result.event_id})
      assert.equal(event.issue_id,issue_id)
      assert.equal(event.build_id,build_id)
    }else assert.equal(result.event_id,null)
    if(expected==='inconclusive'){
      assert.equal(result.after.coverage,50)
      assert.equal(result.after.recommendation,'unknown')
    }
  }
}
