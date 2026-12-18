<script lang="ts">
  import {untrack} from 'svelte';
  import type {Desk} from './workspace.svelte';
  import { samples, label, number, clone, catalog, rate } from './client';
  import { Dices, RotateCcw, ShieldCheck } from '@lucide/svelte';
  import Portrait from './Portrait.svelte';
  let {ws}:Desk=$props();
  const {kind,id}=untrack(()=>ws.modal!);
  const preview=kind==='portrait';
  const agent=untrack(()=>ws.view?.agents[id]);
  const stats=untrack(()=>ws.data?.experience[id]);
  const editable=preview||agent?.node===untrack(()=>ws.data?.device.id);
  const initial=agent?.profile??{name:'',presentation:'',avatar:samples[1]};
  const slots=Object.keys(catalog) as (keyof typeof catalog)[];
  let profile=$state(clone(initial));
  function randomize(){
    for(const k of slots)profile.avatar[k]=Math.floor(Math.random()*catalog[k].length);
  }
</script>
<div class="character">
  <div class="preview">
    <Portrait avatar={profile.avatar} name={profile.name||'Catalog preview'} size={205}/>
    {#if editable}
      <div class="row"><button onclick={randomize}><Dices size={16}/>Shuffle</button>
      <button class="icon" aria-label="Reset appearance" title="Reset" onclick={()=>profile=clone(initial)}><RotateCcw size={16}/></button></div>
    {/if}
    {#if agent}
      <h2>{agent.profile.name}</h2>
      <p>{label(agent.provider)} · {agent.model}</p><small>{number(agent.context)} context · {ws.device(agent.node)}</small>
      <div class="tags">{#each agent.capabilities as c}<code>{c}</code>{/each}</div>
    {:else}<small>Conflux catalog · v1</small><p>Preview original parts. Each new agent makes its own selection.</p>{/if}
  </div>
  <div class="stack">
    {#if agent&&stats}
      <div class="line"><span>Accepted</span><strong>{stats.personal.accepted} of {stats.personal.attempts}</strong></div>
      <div class="line"><span>Reviewer accuracy</span><strong>{rate(stats.personal.accurate,stats.personal.reviews)}</strong></div>
      <div class="line"><span>Other version / family attempts</span><strong>{stats.version.attempts} / {stats.family.attempts}</strong></div>
    {/if}
    {#if editable}
      <div class="form-grid">
        {#if agent}
          <label>Name<input bind:value={profile.name} maxlength="72"/></label>
          <label>Presentation<input bind:value={profile.presentation} maxlength="100"/></label>
        {/if}
        {#each slots as k}
          <label>{label(k)}
            <select aria-label={label(k)} bind:value={profile.avatar[k]}>
              {#each catalog[k] as word,i}<option value={i}>{word}</option>{/each}
            </select>
          </label>
        {/each}
      </div>
    {:else}<p>{profile.presentation} · Only the originating computer can edit this agent.</p>{/if}
  </div>
</div>
<div class="modal-actions">
  <button onclick={()=>ws.close()}>Close</button>
  {#if editable&&agent}
    <button class="primary" disabled={!profile.name.trim()||ws.working} onclick={()=>ws.act('profile',{project:ws.project,agent:id,profile},'Profile updated across enrolled projects')}>Save profile</button>
  {/if}
</div>
