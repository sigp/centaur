import io
from pathlib import Path
import runpy
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

client = SimpleNamespace(**runpy.run_path(str(Path(__file__).with_name("centaur"))))


class ClientTests(unittest.TestCase):
    def setUp(self):
        self.run_id = "123e4567-e89b-12d3-a456-426614174000"
        self.hand = "hnd_abcdef123456"
        self.row = dict(
            run_id=self.run_id,
            owner=True,
            attachable=True,
            hand=self.hand,
            command="trial",
            state="running",
        )
        self.gateway = Mock()
        self.gateway.get.return_value = {"run": self.row}

    def test_stale_and_unauthorized_targets(self):
        self.assertEqual(
            client.choose(self.gateway, self.run_id, self.hand),
            (self.run_id, self.hand),
        )
        with self.assertRaises(ValueError):
            client.choose(self.gateway, self.run_id, "hnd_000000000000")
        for change in [
            {"attachable": False},
            {"owner": False},
            {"hand": "hnd_/../other"},
            {"run_id": "123e4567-e89b-12d3-a456-426614174001"},
        ]:
            self.gateway.get.return_value = {"run": self.row | change}
            with self.assertRaises(ValueError):
                client.choose(self.gateway, self.run_id, self.hand)
        self.gateway.open.assert_not_called()

    def test_picker_uses_original_selection(self):
        self.gateway.get.return_value = {
            "runs": [self.row | {"attachable": False}, self.row]
        }
        with (
            patch("builtins.input", return_value="1"),
            patch("sys.stdout", io.StringIO()),
        ):
            self.assertEqual(client.choose(self.gateway), (self.run_id, self.hand))
        self.gateway.get.assert_called_once_with()

    def test_logs_are_text_and_cannot_issue_terminal_commands(self):
        self.gateway.get.return_value = {"output": "line\x1b[2J\n\x9b\u202eclean"}
        with patch("sys.stdout", new_callable=io.StringIO) as out:
            client.logs(self.gateway, self.run_id, self.hand, False)
        self.assertEqual(out.getvalue(), "line[2J\nclean")
        self.gateway.get.assert_called_once_with(f"/{self.run_id}/output/{self.hand}")

    def test_no_login_cookie_redirect(self):
        gateway = client.Gateway.__new__(client.Gateway)
        gateway.cookie = "CF_Authorization=fixture"
        gateway.origin = "https://example.org"
        gateway.host = "example.org"
        with patch("websocket.create_connection") as connect:
            connect.return_value.status = 302
            with self.assertRaises(ValueError):
                gateway.open(self.run_id, self.hand)
            self.assertEqual(connect.call_args.kwargs["redirect_limit"], 0)
            connect.return_value.close.assert_called_once()


if __name__ == "__main__":
    unittest.main()
