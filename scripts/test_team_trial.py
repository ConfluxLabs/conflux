"""No accounts, subprocesses, network, model files or VM required."""
from copy import deepcopy
import json
import time
import unittest
from unittest.mock import Mock

from team_trial import assess, decision_receipt, participants, verify_scope


class TeamScope(unittest.TestCase):
    def test_receipt_requires_the_explanations_and_all_three_proofs(self):
        plan = dict(text="Plan a task", links=["task", "a"*64])
        result = dict(text="Adopted", links=["task", "winner", "b"*64],
                      evidence=["edit", "proof", "first", "second"])
        reviews = {peer:dict(reruns=[dict(proof=peer)]) for peer in ("first","second")}
        candidate = dict(task="task",artifact="edit",checks=[dict(proof="proof")],reviews=reviews)
        view = dict(candidates={"winner":candidate}, knowledge=dict(plan=plan))
        state = dict(view=view, decision_limits={})
        self.assertIsNone(decision_receipt(state, "winner"))
        view["knowledge"]["result"] = result
        receipt = decision_receipt(state,"winner")
        self.assertEqual(len(receipt),64)
        result["text"] = "Different decision"
        self.assertNotEqual(decision_receipt(state,"winner"),receipt)
        for edit in [
            lambda s:s["decision_limits"].update(plan={"status":"historical"}),
            lambda s:s["decision_limits"].update(result={"status":"provisional"}),
            lambda s:s["view"]["knowledge"]["plan"].update(text=" "),
            lambda s:s["view"]["knowledge"]["result"]["evidence"].remove("proof"),
            lambda s:s["view"]["knowledge"]["result"]["evidence"].append("proof"),
            lambda s:s["view"]["knowledge"]["result"].update(links=["task","winner","a"*64]),
            lambda s:s["view"]["knowledge"].update(extra=plan),
        ]:
            with self.subTest(edit=edit),self.assertRaises(RuntimeError):
                updated=deepcopy(state)
                edit(updated)
                decision_receipt(updated,"winner")

    def setUp(self):
        self.members = ["alpha", "bravo", "charlie"]
        self.plan = dict(members=self.members,phase="roster",version=1,work=True,run="trial")
        self.view = dict(project="trial",conflicts=[],spec=dict(publish=False,checks=["boarding"]),
                         snapshot="expected",objectives={"obj":dict(title="Boarding",revision=1)},
                         messages=[dict(channel="project",author="alpha",text=json.dumps(self.plan))])
        policy = dict(owner="alpha",publisher="alpha",allow_publish=False,
                      grants={member:dict(trusted=True,role="executor" if i else "owner",
                                          expires=int(time.time())+1800 if i else 0)
                              for i,member in enumerate(self.members)})
        self.state = dict(view=self.view,policy=policy,accounts={},bindings=[])
        self.expected = deepcopy(self.view)

    def test_locally_selected_trial_requires_the_right_signed_roster(self):
        def validate(work=True):
            return participants(self.state, "alpha", "trial", work)
        self.assertEqual(validate(), self.members)
        with self.assertRaises(RuntimeError):
            validate(False)
        self.state["policy"]["grants"]["bravo"]["role"] = "owner"
        with self.assertRaises(RuntimeError):
            validate()
        self.state["policy"]["grants"]["bravo"].update(role="executor",expires=0)
        with self.assertRaises(RuntimeError):
            validate()
        self.view["messages"][0]["author"] = "bravo"
        self.assertIsNone(validate())

    def test_each_operator_controls_the_number_and_spacing_of_rounds(self):
        agreed = dict(cycles=3,cycle=1,interval=300,restart_every=1,version=1)
        self.plan["schedule"] = agreed
        self.view["messages"][0]["text"] = json.dumps(self.plan)
        self.assertEqual(participants(self.state, "alpha", "trial", True, agreed), self.members)
        for key in ("cycle","cycles","interval","version","restart_every"):
            with self.assertRaises(RuntimeError):
                participants(self.state, "alpha", "trial", True, {**agreed, key:agreed[key]+1})

    def test_no_change_to_test_inputs_or_local_provider_grants(self):
        verify_scope(self.state, self.expected, "alpha")
        for edit in (
            lambda s: s["view"]["spec"]["checks"].append("extra"),
            lambda s: s["view"].update(snapshot="other"),
            lambda s: s["view"]["objectives"]["obj"].update(title="edited"),
            lambda s: s["policy"].update(allow_publish=True),
            lambda s: s["bindings"].append(dict(provider="local",projects=["other"])),
            lambda s: s["bindings"].append(dict(provider="external",projects=["trial"])),
            lambda s: s["accounts"].update(paid={}),
        ):
            other = deepcopy(self.state)
            edit(other)
            with self.assertRaises(RuntimeError):
                verify_scope(other, self.expected, "alpha")

    def test_detached_preflight_never_allows_a_candidate(self):
        self.state.update(example=False,enrolled=False,replicated_input=False,
                          contribution=dict(enabled=False),jobs=[])
        for released in ({"original_reproduced":True}, {"transport_only":True}):
            verify_scope(self.state,self.expected,"alpha",released=released)
            for key,value in (("publication_order",["winner"]), ("candidates",{"winner":{}})):
                changed = deepcopy(self.state)
                changed["view"][key] = value
                with self.assertRaises(RuntimeError):
                    verify_scope(changed,self.expected,"alpha",released=released)

    def test_completed_round_survives_detach_only_at_the_agreed_revision(self):
        old, new = "1"*40, "2"*40
        self.expected["spec"]["repos"] = [dict(name="demo", revision=old)]
        self.view["spec"]["repos"] = [dict(name="demo", revision=new)]
        commit = dict(repo="demo",base=old,commit=new)
        self.view.update(publication_order=["winner"],
                         candidates={"winner":dict(adopted=[commit],published=[])})
        self.state.update(example=True,enrolled=True,replicated_input=True,states={"task":"completed"},
                          gates={"winner":"adopted"},contribution=dict(enabled=False),jobs=[])
        verify_scope(self.state, self.expected, "alpha")
        released = dict(candidate="winner",revision=new)
        with self.assertRaises(RuntimeError):
            verify_scope(self.state, self.expected, "alpha", released=released)
        self.state.update(example=False,enrolled=False,replicated_input=False)
        with self.assertRaises(RuntimeError):
            verify_scope(self.state, self.expected, "alpha")
        verify_scope(self.state, self.expected, "alpha", released=released)
        for edit in (
            lambda s: s.update(replicated_input=True),
            lambda s: s.update(enrolled=True),
            lambda s: s["contribution"].update(enabled=True),
            lambda s: s["jobs"].append("unexpected"),
            lambda s: s["view"]["spec"]["checks"].clear(),
            lambda s: s["view"]["spec"]["repos"][0].update(revision="3"*40),
            lambda s: s["view"]["publication_order"].clear(),
            lambda s: s["view"]["candidates"]["winner"]["adopted"][0].update(base="3"*40),
            lambda s: s["view"]["candidates"]["winner"]["adopted"][0].update(commit="3"*40),
            lambda s: s["view"]["candidates"]["winner"].update(published=["unexpected"]),
            lambda s: s["states"].update(task="running"),
            lambda s: s["gates"].update(winner="review"),
        ):
            other = deepcopy(self.state)
            edit(other)
            with self.assertRaises(RuntimeError):
                verify_scope(other,self.expected,"alpha",released=released)

    def test_every_voter_must_present_an_independent_rerun(self):
        proofs = {"base":None,"left":"bob","right":"carol"}
        validation = dict(problem=None)
        fields = dict(version=2, truncated=False)
        def proof(op,project,object,inspect):
            self.assertEqual((op,project,inspect),("evidence","trial",True))
            return dict(report=dict(artifact="edited",check="boarding",status=0,reviewer=proofs[object],**fields),
                        validation=validation)
        def vote(token):
            return dict(approve=True,blocking=False,evidence="Passed",reruns=[dict(proof=token,passed=True)])
        votes = dict(bob=vote("left"),carol=vote("right"))
        self.view.update(agents={key:dict(node=device) for key,device in
                                zip(["alice","bob","carol"],self.members)},
                         candidates=dict(c=dict(authors=["alice"],validator="bravo",published=False,
                                                adopted=False,checks=[dict(proof="base",passed=True)],
                                                reviews=votes,artifact="edited")))
        def receipt():
            return assess(Mock(rpc=proof),"trial",self.view,"c",self.members)
        self.assertEqual(len(receipt()),64)
        for changes in [dict(truncated=True), dict(version=1)]:
            fields.update(changes)
            with self.assertRaises(RuntimeError):
                receipt()
            fields.update(truncated=False, version=2)
        for validation in [None, {}, dict(problem="unexpected output")]:
            with self.assertRaises(RuntimeError):
                receipt()
        validation = dict(problem=None)
        for key, value in [("approve",False),("blocking",True),("evidence"," "),
                           ("reruns",[dict(proof="left",passed=True)])]:
            votes["carol"] = dict(vote("right"),**{key:value})
            with self.assertRaises(RuntimeError):
                receipt()
        votes["carol"] = vote("right")
        self.view["agents"]["carol"]["node"] = "alpha"
        with self.assertRaises(RuntimeError):
            receipt()


if __name__ == "__main__":
    unittest.main()
