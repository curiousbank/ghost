from importlib.machinery import SourceFileLoader
from importlib.util import module_from_spec, spec_from_loader
from pathlib import Path

loader = SourceFileLoader("ghost", str(Path(__file__).resolve().parents[1] / "ghost"))
spec = spec_from_loader("ghost", loader)
ghost = module_from_spec(spec)
loader.exec_module(ghost)
