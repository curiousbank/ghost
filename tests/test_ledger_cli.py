from pathlib import Path
from unittest import TestCase, main, mock

from load_connector import ghost


class LedgerCliTest(TestCase):
    def test_native_method_and_stdin_pass_to_local_process(self):
        for args in (["getblockchaininfo"], ["-stdin", "help"], ["-named", "getblockhash", "height=1"]):
            with mock.patch.object(ghost.os, "execvp") as execute:
                ghost.local_rpc(args)
                execute.assert_called_once_with("maza-cli", ["maza-cli", "-rpcconnect=127.0.0.1", *args])

    def test_no_remote_endpoint_flags_or_shell(self):
        for args in ([], ["-rpcconnect=example.test","help"], ["help;ls"]):
            with self.assertRaises(ghost.Refused):
                ghost.local_rpc(args)

    def test_prepare_requires_new_outgoing_payment(self):
        item = {"payment":"leg","direction":"receive","txid":None,"received":False}
        packet = {"version":"ghost-ledger/1","network":ghost.NETWORK,"plan":"plan","state":"ready","payments":[item]}
        for updates in ({"direction":"receive"}, {"direction":"pay","txid":"1"*64}, {"direction":"pay","received":True}):
            with self.assertRaises(ghost.Refused):
                ghost.prepare_payment(dict(packet,payments=[dict(item,**updates)]),"plan","leg","500","ignored")

    def test_prepare_builds_only_exact_unsigned_request(self):
        item = dict(payment="leg", direction="pay", txid=None, received=False, payu="123000", source="source", destination="dest")
        packet = dict(version="ghost-ledger/1",network=ghost.NETWORK,plan="plan",state="ready",payments=[item])
        with mock.patch.object(ghost,"public_der",return_value=b"public"), mock.patch.object(ghost,"request_ok"), mock.patch.object(ghost,"build",return_value=({"fee_atoms":"300"},"unsigned")) as build:
            result = ghost.prepare_payment(packet,"plan","leg","400","key")
            request, source, rate = build.call_args.args
            self.assertEqual((request["amount_atoms"],request["destination"],request["max_fee_atoms"],source,rate),("123000","dest","400","source",None))
            self.assertEqual(result["unsigned_hex"],"unsigned")


if __name__ == "__main__":
    main()
