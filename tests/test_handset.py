import hashlib
import sqlite3
import time
from pathlib import Path
from unittest import TestCase, mock

from load_connector import ghost as g


class HandsetTest(TestCase):
    def test_public_text_is_bounded_by_bytes(self):
        self.assertEqual(g.op_return("☄".encode()).hex(), "6a03e29884")
        for payload in [b"", b"x"*76]:
            with self.assertRaises(g.Refused):
                g.op_return(payload)

    def test_observer_uses_only_fixed_reads_and_no_fabricated_balance(self):
        called = []
        def rpc(method,*args):
            called.append(method)
            if method == "getwalletinfo":
                raise g.Refused("wallet absent")
            return {"getnetworkinfo":{"connections":0}, "getblockhash":g.GENESIS,
                    "getblockchaininfo":{"chain":"main","blocks":20,"headers":22,"initialblockdownload":True}}[method]
        reading = g.readings(rpc)
        self.assertIsNone(reading["balance"])
        self.assertEqual("absent", reading["wallet"])
        self.assertEqual(20, reading["blocks"])
        self.assertEqual(set(called), {"getblockchaininfo","getblockhash","getnetworkinfo","getwalletinfo"})

    def test_lost_broadcast_response_reconciles_exact_signed_bytes_and_single_input(self):
        db = sqlite3.connect(":memory:")
        db.execute("create table handset(outpoint text primary key,ticket text unique,terms text,raw text,txid text,reported integer default 0)")
        window = {"id":"ticket","expires":int(time.time())+100}
        order = {"window":window,"payu":"20000"}
        calls = []
        def rpc(method,*args):
            if method=="sendrawtransaction":
                calls.append(args[0])
                raise g.Refused("timeout")
            if not calls:
                raise g.Refused("missing")
            return {"txid":"f"*64,"confirmations":1}
        with mock.patch.object(g,"handset_tx",return_value=("1234","f"*64)) as sign:
            with self.assertRaises(g.Refused):
                g.execute_order(db,window,order,"a:0",rpc)
            self.assertEqual(g.execute_order(db,window,order,"a:0",rpc)["txid"],"f"*64)
            with self.assertRaises(g.Refused):
                g.execute_order(db,window,dict(order,payu="30000"),"a:0",rpc)
            sign.assert_called_once()
        self.assertEqual(calls,["1234"])
        db.close()

    def test_mempool_or_block_evidence_required_after_ambiguous_response(self):
        def rpc(method,*args):
            if method=="gettransaction":
                return {"txid":"f"*64,"confirmations":0}
            raise g.Refused("missing from pool")
        self.assertFalse(g.known_tx("f"*64,rpc))
