<script lang="ts">
 import {onMount} from 'svelte';
 import {Session,pathPart,message,time} from './api';
 type Proposal={proposal_id:string;author_id:string;owner:string;revision:number;created_at:string;hypothesis:string;event_id:string;status:string;stale:boolean;reason?:string;evidence_refs:string[];verification_steps:string[];counterevidence:string[]};
 let {client,project,issue,canWrite}:{client:Session;project:string;issue:string;canWrite:boolean}=$props();
 let rows=$state<Proposal[]>([]),reason=$state<Record<string,string>>({}),error=$state(''),task=$state(''),busy=$state(false);
 async function load(){
   try{
    const v=await client.request<{items:Proposal[];beads_id:string}>('/operations/list_proposals','POST',{project_id:project,issue_id:issue});
    rows=v.items;task=v.beads_id;
   }catch(e){error=message(e)}
 }
 async function review(p:Proposal,decision:string){
   busy=true;error='';
   try{await client.request('/projects/'+pathPart(project)+'/review','POST',{proposal_id:p.proposal_id,revision:p.revision,reason:reason[p.proposal_id],decision});}
   catch(e){error=message(e)}
   finally{await load();busy=false}
 }
 onMount(load)
</script>
{#if error}<p class="danger" role="alert">{error}</p>{/if}
{#if rows?.length||task}
<section class="panel box">
<h2>Proposed diagnoses {task?'· '+task:''}</h2>
{#each rows as p}
 <article>
 <small>{p.author_id} · {p.owner} · {time(p.created_at)} UTC · {p.status} {p.stale?'· stale evidence':''}</small>
 <p>{p.hypothesis}</p>
 <small>Event {p.event_id} · {p.evidence_refs.join(', ')}</small>
 {#each p.counterevidence as counter}<p>Counterevidence · {counter}</p>{/each}
 <ol>{#each p.verification_steps as step}<li>{step}</li>{/each}</ol>
 {#if p.reason}<p>{p.reason}</p>{/if}
 {#if canWrite && p.status==='pending'}
 <input aria-label="Review reason" placeholder="Reason for decision" maxlength="900" bind:value={reason[p.proposal_id]}/>
 <button disabled={busy||p.stale||!reason[p.proposal_id]?.trim()} onclick={()=>review(p,'accepted')}>Accept</button>
 <button disabled={busy||!reason[p.proposal_id]?.trim()} onclick={()=>review(p,'rejected')}>Reject</button>
 {/if}
 </article>
{/each}
</section>
{/if}
<style>article{border-top:1px solid var(--edge);padding:16px 0}article p{margin:8px 0}section{margin-bottom:20px}button{margin:6px}</style>
