<script lang="ts">
 import {Session,message} from './api';
 let {client,project,query}:{client:Session;project:string;query:URLSearchParams}=$props();
 type Band={above_ms:number;through_ms:number|null};
 type Group={
   game:Record<string,string>;measured_launches:number;crashed:number;hung:number;crash_percent:number;hang_percent:number;
   frame_summary:{p50:Band;p95:Band;p99:Band;frames:number}|null;
   peak_ram_mib:number|null;peak_vram_mib:number|null;duration_ms:number;
 };
 let report=$state<{items:Group[];truncated:boolean}>(), error=$state(''), busy=$state(false);
 const band=(n?:Band)=>n?(n.through_ms===null?'over '+n.above_ms+' ms':'('+n.above_ms+', '+n.through_ms+'] ms'):'—';
 async function load(e:SubmitEvent){
   e.preventDefault();
   if(busy)return;
   const params:Record<string,string>={project_id:project,source:query.get('source')??'trusted'};
   for(const k of ['build_id','environment','channel','from','to']){
     const value=query.get(k);
     if(value)params[k]=value;
   }
   for(const [k,v] of new FormData(e.target as HTMLFormElement)){
     if(v)params[k]=String(v).trim();
   }
   busy=true;report=undefined;error='';
   try{report=await client.request('/operations/get_hardware_groups','POST',params)}
   catch(err){error=message(err)}
   finally{busy=false}
 }
</script>
<section class="panel box">
 <h2>Hardware and frame times</h2>
 {#if query.get('build_id') && query.get('environment') && query.get('channel')}
  <p>Launches with a recorded 10 s window. Groups under five launches are hidden. A launch can appear on multiple maps.</p>
  <form onsubmit={load}>
   <label>Measurements<select name="origin"><option value="session">Game sessions</option><option value="ci">CI scene</option></select></label>
   <label>Map<input name="map" placeholder="All maps" maxlength="24"/></label>
   <label>GPU<input name="gpu" placeholder="All families" maxlength="24"/></label>
   <label>Driver<input name="driver" placeholder="All branches" maxlength="24"/></label>
   <button class="primary" disabled={busy}>{busy?'Loading…':'Compare hardware'}</button>
  </form>
  {#if error}<p class="danger" role="alert">{error}</p>{/if}
  {#if report}
   {#each report.items as item}
    {@const g=item.game}
    <details data-gpu={g.gpu}>
     <summary>
      <strong>{g.map??'—'} · {g.gpu??'—'} · {g.driver??'—'}</strong>
      <span>{item.measured_launches} launches</span>
      <meter aria-label="Launches with a crash" min="0" max="100" value={item.crash_percent}></meter>
      <b>{item.crash_percent.toFixed(2)}% crashed</b>
     </summary>
     <p>{g.rhi??'—'} · RAM group {g.ram??'—'} GiB · Content {g.content??'—'}</p>
     <p>{item.crashed} launches with a crash · {item.hung} with a suspected hang ({item.hang_percent.toFixed(2)}%)</p>
     <p>{item.duration_ms/1000} s across windows · {item.frame_summary?.frames??'—'} frames</p>
     <p>p50 {band(item.frame_summary?.p50)} · p95 {band(item.frame_summary?.p95)} · p99 {band(item.frame_summary?.p99)}</p>
     <p>Peak RAM {item.peak_ram_mib??'—'} MiB · Peak VRAM {item.peak_vram_mib??'—'} MiB</p>
    </details>
   {:else}<p role="status">No groups meet the measurement and privacy thresholds.</p>{/each}
   {#if report.truncated}<p>Showing 50 groups. Narrow your filters.</p>{/if}
   <p>These are associations. The cause of a crash requires separate evidence. Missing or suppressed metrics appear as —.</p>
  {/if}
 {:else}
  <p>Apply a build, environment and channel above to compare launches under matching conditions.</p>
 {/if}
</section>
<style>
 .box{margin:18px 0}
 p,label{color:var(--hint);font-size:14px}
 form,summary{display:flex;align-items:end;gap:12px;flex-wrap:wrap}
 label{flex:1;min-width:120px}
 input,select{width:100%;margin-top:5px}
 details{margin-top:14px;border-top:1px solid var(--edge);padding-top:14px;overflow-wrap:anywhere}
 summary{align-items:center;cursor:pointer;font-size:14px}
 summary strong::before{content:'▸ ';color:var(--accent)}
 details[open] strong::before{content:'▾ '}
 meter{flex:1;min-width:76px;accent-color:var(--accent)}
</style>
