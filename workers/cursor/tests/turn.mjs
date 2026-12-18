import assert from "node:assert/strict";
import {test} from "node:test";
import {perform} from "../dist/turn.js";

const key="fixture-do-not-log";
const prompt={prompt:"Which station?",system:"Answer in JSON.",max_tokens:64,schema:{type:"object"}};
const request={version:1,key,model:"city",prompt};
const init={type:"system",tools:[],model:{id:"city"}};
const assistant={type:"assistant",message:{content:[{type:"text",text:'{"station":"East"}'}]}};
const done={status:"finished",structuredOutput:{station:"East"},model:{id:"city"},durationMs:20,
  usage:{inputTokens:18,outputTokens:6}};

function make(events=[init,assistant],result=done){
  const frames=[];
  const calls={created:0,closed:0,cancelled:0};
  const sdk={
    Cursor:{models:{list:async options=>{assert.deepEqual(options,{apiKey:key});return [{id:"city"}]}}},
    Agent:{create:async options=>{
      calls.created++;
      assert.equal(options.apiKey,key);
      assert.deepEqual(options.model,{id:"city",maxMode:false});
      assert.deepEqual(options.tools,[]);
      assert.deepEqual(options.agents,{});
      assert.deepEqual(options.mcpServers,{});
      assert.deepEqual(options.local.dirs,[]);
      assert.deepEqual(options.local.settingSources,[]);
      assert.equal(options.local.loadParentRules,false);
      assert.equal(options.local.enableAgentRetries,false);
      assert.equal((await options.local.onToolApproval({})).kind,"rejected");
      return {
        async send(text,run){
          assert.equal(text,prompt.prompt);
          assert.deepEqual(run,{limits:{maxSteps:1,maxOutputTokens:64},outputSchema:prompt.schema});
          return {
            async *stream(){for(const item of events){if(item==="interrupt")process.emit("SIGTERM");else if(item instanceof AbortController)item.abort();else yield item;}},
            async wait(){return result;},
            async cancel(){calls.cancelled++;}
          };
        },
        close(){calls.closed++;}
      };
    }}
  };
  const send=(value=request,signal)=>perform(JSON.stringify(value),sdk,frame=>frames.push(frame),signal);
  return {frames,calls,send};
}

test("model list and a closed text-only turn",async()=>{
  const {frames,calls,send}=make();
  await send({operation:"models",version:1,key});
  await send();
  assert.deepEqual(frames,[{version:1,models:["city"]},{delta:'{"station":"East"}'},
    {text:'{"station":"East"}',input:18,output:6,millis:20}]);
  assert(!JSON.stringify(frames).includes(key));
  assert.deepEqual(calls,{created:1,closed:1,cancelled:0});
});
test("unsupported input never opens an agent",async()=>{
  const {calls,send}=make();
  for(const option of [{version:2},{model:"auto"},{key:""},{prompt:{}},{operation:"other"}]){
    await assert.rejects(send({...request,...option}));
  }
  assert.equal(calls.created,0);
});
test("tools, task handoffs and interruptions cancel the run",async()=>{
  for(const event of [{...init,tools:["read"]},{...init,model:{id:"other"}},{type:"tool_call"},
      {type:"assistant",message:{content:[{type:"tool_use"}]}},{type:"task"},{type:"request"},"interrupt"]){
    const {calls,frames,send}=make([event]);
    await assert.rejects(send());
    assert.deepEqual(calls,{created:1,closed:1,cancelled:1});
    assert.deepEqual(frames,[]);
  }
});
test("an incomplete or rerouted response never becomes a final result",async()=>{
  for(const result of [{...done,status:"error"},{...done,structuredOutput:undefined},{...done,model:{id:"other"}}]){
    const {calls,frames,send}=make([init,assistant],result);
    await assert.rejects(send());
    assert.equal(calls.closed,1);
    assert.equal(frames.length,1);
    assert.equal(typeof frames[0].delta,"string");
  }
});

test("a closed authorization pipe cancels work without a final result",async()=>{
  const controller=new AbortController();
  const {calls,send,frames}=make([init,controller]);
  await assert.rejects(send(request,controller.signal));
  assert.deepEqual(calls,{created:1,closed:1,cancelled:1});
  assert.deepEqual(frames,[]);
  await assert.rejects(send(request,controller.signal));
  assert.equal(calls.created,1);
});
