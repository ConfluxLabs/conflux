<script lang="ts">
  import {onMount,untrack} from 'svelte';
  import {Copy,LockKeyhole,RefreshCw,ShieldOff} from '@lucide/svelte';
  import type {Desk} from './workspace.svelte';
  import {request,short,number,type AccountUsage,type TokenTotals} from './client';
  import Usage from './AccountUsage.svelte';
  let {ws}:Desk=$props();
  const account=untrack(()=>ws.modal!.id);
  type Cost={micros:number;units:number};
  type Payment={expires:number;kind:string;ceiling_micros?:number};
  type Status={
    usage:AccountUsage;
    model_usage:{model:string;provider:string;tokens:TokenTotals}[];
    authorization:{provider:string;payment:Payment}|null;
    allowance:{capacity:number;spent:number;billed_micros:number;cap_micros:number;outstanding:Record<string,Cost>};
    in_flight:string[];remaining:Cost;urgent:Cost;
    models:{id:string;provider:string;model:string;payment:Payment}[]
  };
  type Receipt={id:number;at:number;action:string;details:null|{
    maximum?:Cost;actual?:Cost;reservation?:string;urgent?:boolean;provider?:string;
    capacity?:number;cap_micros?:number;payment?:Payment
  }};
  const titles:Record<string,string>={allowance:'Limits recorded',authorize:'Access authorized',withdraw:'Access withdrawn',reserve:'Reserved',settle:'Settled'};
  function money(micros:number){
    return (micros/1000000).toLocaleString('en-US',{style:'currency',currency:'USD',minimumFractionDigits:2,maximumFractionDigits:6});
  }
  const when=(time:number)=>new Date(time*1000).toLocaleString();
  let data=$state.raw<Status|null>(null);
  let history=$state.raw<Receipt[]>([]);
  let loading=$state(false);
  let more=$state(false);
  let confirm=$state(false);
  let active=true;
  let grant=$derived(data?.authorization);
  let authorized=$derived(grant&&grant.payment.expires>(ws.data?.time??0));
  async function read(append=false){
    if(loading)return;
    loading=true;
    confirm=false;
    try{
      const before=append?history.at(-1)?.id:undefined;
      const [status,rows]=await Promise.all([
        request<Status>('account',{account}),
        request<Receipt[]>('billing_history',{account,before})
      ]);
      if(!active)return;
      data=status;
      more=rows.length===100;
      history=append?[...history,...rows]:rows;
    }catch(e){if(active)ws.issue=String(e);}
    finally{loading=false;}
  }
  onMount(()=>{void read();return ()=>active=false;});
</script>
<div class="stack">
  <div class="line">
    <div class="grow"><h3>{account}</h3><small>Local records · {grant?.provider??'No account grant'}</small></div>
    <button disabled={loading||ws.working} onclick={()=>read()}><RefreshCw size={14}/>Refresh</button>
  </div>
  {#if data}
    {#if grant}
      <div class="hint"><LockKeyhole size={16}/>
        {grant.payment.kind==='included'?'Included usage only':'Metered · hard ceiling '+money(grant.payment.ceiling_micros??0)}
        · {authorized?'Expires':'Expired'} {when(grant.payment.expires)}</div>
    {:else}<p>Authorization is inactive. Usage and open reservations remain on this computer.</p>{/if}
    {#if data.usage}<Usage usage={data.usage} detailed/>{/if}
    {#if data.model_usage?.length}
      <details>
        <summary>Tokens by model · {data.model_usage.length}</summary>
        {#each data.model_usage as row}
          <div class="item">
            <strong>{row.model}</strong>
            <div class="line"><span>{row.provider} · {number(row.tokens.calls)} calls</span>
              <b>{number(row.tokens.input)} in · {number(row.tokens.output)} out</b></div>
            {#if row.tokens.unreported}<small class="amber">{number(row.tokens.unreported)} without token reports</small>{/if}
          </div>
        {/each}
      </details>
    {/if}
    <dl>
      <dt>Local invocations</dt><dd>{data.allowance.spent} / {data.allowance.capacity}</dd>
      <dt>Routine calls in local budget</dt><dd>{authorized?data.remaining.units:0}</dd>
      <dt>Directed calls in local budget</dt><dd>{authorized?data.urgent.units:0}</dd>
      <dt>Settled charges</dt><dd>{money(data.allowance.billed_micros)}</dd>
      <dt>Local spending limit</dt><dd>{money(data.allowance.cap_micros)}</dd>
    </dl>
    {#if data.models.length}
      <h4>Assigned models</h4>
      {#each data.models as m}<div class="line"><span>{m.model}</span><small>{m.provider}</small></div>{/each}
    {/if}
    {#if Object.keys(data.allowance.outstanding).length}
      <section><h4>Open reservations</h4>
        {#each Object.entries(data.allowance.outstanding) as [id,cost]}
          <div class="item">
            <div class="line"><b>{data.in_flight.includes(id)?'In progress':'Awaiting reconciliation'}</b><span>{cost.units} call · {money(cost.micros)}</span></div>
            <button class="text-btn mono" title={id} onclick={()=>ws.copy(id)}><Copy size={13}/>Copy reservation {short(id)}</button>
          </div>
        {/each}
        <p>Confirm final usage with the provider before running <code>confluxd account settle</code>. Pending charges stay reserved across restarts.</p>
      </section>
    {/if}
    {#if grant||data.models.length}
      {#if confirm}
        <p class="warning">Stop calls and remove all models billed to {account} from this computer’s projects. Credentials, history and unresolved charges stay on this device.</p>
        <div class="row">
          <button disabled={ws.working} onclick={()=>confirm=false}>Cancel</button>
          <button class="danger" disabled={ws.working} onclick={()=>ws.act('withdraw',{account},'Local account access withdrawn')}>Confirm withdrawal</button>
        </div>
      {:else}
        <button disabled={loading||ws.working} onclick={()=>confirm=true}><ShieldOff size={14}/>Withdraw account access</button>
      {/if}
    {/if}
    <section><h4>Activity</h4>
      {#each history as item (item.id)}
        {@const info=item.details}
        {@const cost=info?.actual??info?.maximum}
        <div class="item">
          <div class="line"><strong>{titles[item.action]??item.action}</strong><small>{when(item.at)}</small></div>
          {#if cost&&info?.reservation}
            <div class="line"><code title={info.reservation}>{short(info.reservation)}</code>
              <small>{cost.units} {cost.units===1?'call':'calls'} · {money(cost.micros)}{info.urgent?' · Directed':''}</small></div>
          {:else if info?.capacity!==undefined}<p>{info.capacity} calls · {money(info.cap_micros??0)} limit</p>
          {:else if info?.payment}<p>{info.provider} · until {when(info.payment.expires)}</p>{/if}
        </div>
      {:else}<p>No usage has been recorded.</p>{/each}
      {#if more}<button class="wide" disabled={loading} onclick={()=>read(true)}>Earlier activity</button>{/if}
    </section>
  {:else if loading}<p>Opening local history…</p>{/if}
</div>
