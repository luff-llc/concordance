#!/usr/bin/env python3
"""Read a participant's explicitly shared project bundles from a CLI or a local stdio MCP server."""
import argparse
import json
from pathlib import Path
import re
import sys

from typeset_review import SCHEMA, read, report, require


def terms(text):
    return set(re.findall(r"[\w.-]+", text.casefold()))


def visible_projects(path):
    manifest = read(path)
    require(manifest.get("format") == "typeset-library/v1", "unexpected library format")
    projects = {}
    for project in manifest["projects"]:
        key = project["id"]
        require(isinstance(key,str) and re.fullmatch(r"[a-z][a-z0-9.-]{0,100}", key) and key not in projects, "invalid or duplicate project ID")
        title, purpose = project["title"], project["purpose"]
        require(isinstance(title,str) and title.strip() and isinstance(purpose,str), "invalid project title or purpose")
        selected = Path(project["bundle"])
        require(not selected.is_absolute(), "select a bundle within the shared directory")
        selected = (path.parent / selected).resolve(strict=True)
        require(selected.is_relative_to(path.parent.resolve()) and selected.is_file(), "bundle outside shared directory")
        projects[key] = {"title":title, "purpose":purpose, "path":selected}
    return projects


def load_project(library, key):
    projects = visible_projects(library)
    require(key in projects, "project unavailable")
    bundle = read(projects[key]["path"])
    assessment = report(bundle, read(SCHEMA))
    return projects[key], bundle, assessment


def items(bundle, assessments):
    for claim in bundle["claims"]:
        yield {"kind":"claim", "id":claim["id"], "text":claim["statement"], "record":claim,
               "links":[{"kind":"check", "id":c["id"]} for c in bundle["checks"] if c["claim"] == claim["id"]]}
    for check in bundle["checks"]:
        result = assessments["assessments"][check["id"]]
        yield {"kind":"check", "id":check["id"], "text":f"{result['outcome']} by {check['attribution']['author']['id']}",
               "record":check, "assessment":result, "links":[{"kind":"claim","id":check["claim"]}]}
    for kind, field in (("request","requests"),("decision","decisions")):
        for row in bundle[field]:
            links = [{"kind":"claim","id":row["claim"]}] if row.get("claim") else []
            if row.get("requestId"):
                links.append({"kind":"request","id":row["requestId"]})
            check_id = row.get("checkId") or (row.get("response") or {}).get("checkId")
            if check_id:
                links.append({"kind":"check","id":check_id})
            yield {"kind":kind,"id":row["id"], "text":row.get("text") or row.get("reason") or row.get("state"),
                   "record":row, "links":links}


def lookup(library, name, args):
    if name == "project_list":
        return [{"id":key,"title":value["title"],"purpose":value["purpose"]} for key,value in visible_projects(library).items()]
    project, bundle, assessment = load_project(library, args["project"])
    if name == "project_brief":
        return {"title":project["title"], "purpose":project["purpose"], "source":bundle["source"],
                "claims":[{"id":row["id"],"statement":row["statement"]} for row in bundle["claims"]],
                "unchecked":assessment["unchecked"], "warnings":bundle.get("warnings",[]),
                "requests":[{"id":r["id"],"state":r["state"],"to":r.get("to")} for r in bundle["requests"]],
                "decisions":[{"id":d["id"],"decision":d.get("decision"),"claim":d.get("claim")} for d in bundle["decisions"]]}
    rows = items(bundle,assessment)
    if name == "project_read":
        for row in rows:
            if row["kind"] == args["kind"] and row["id"] == args["id"]:
                return {"source":bundle["source"], **row}
        raise ValueError("record unavailable")
    require(name == "project_search", "unrecognized tool")
    query = terms(args["query"])
    require(query and len(query) <= 40, "expected 1–40 query terms")
    matches = []
    for row in rows:
        title = terms(row["id"] + " " + (row["text"] or ""))
        body = terms(json.dumps(row["record"], ensure_ascii=False))
        score = 3 * len(query & title) + len(query & body)
        if score:
            matches.append((score,row))
    matches.sort(key=lambda item: (-item[0],item[1]["kind"],item[1]["id"]))
    limit = args.get("limit",20)
    require(type(limit) is int and 1 <= limit <= 100, "limit must be 1–100")
    return {"source":bundle["source"],"total":len(matches),
            "results":[{k:row[k] for k in ("kind","id","text","links")} for _,row in matches[:limit]]}


NAMES = {
    "project_list": ("List projects this participant can read.", []),
    "project_brief": ("Read one project's purpose, revision, open claims and requests.", ["project"]),
    "project_search": ("Search one project's contributed records and citation links.", ["project","query"]),
    "project_read": ("Read one record by kind and ID, including its references.", ["project","kind","id"]),
}


def schema(name):
    description, required = NAMES[name]
    props = {field:{"type":"string"} for field in required}
    if name == "project_search":
        props["limit"] = {"type":"integer","minimum":1,"maximum":100}
    return {"name":name,"description":description,
            "inputSchema":{"type":"object","properties":props,"required":required,"additionalProperties":False},
            "annotations":{"readOnlyHint":True,"openWorldHint":False}}


def call(path, name, args):
    require(name in NAMES, "unknown tool")
    spec = schema(name)["inputSchema"]
    require(isinstance(args,dict) and set(spec["required"]) <= args.keys() <= spec["properties"].keys(), "invalid arguments")
    require(all(isinstance(args[k],str) for k in spec["required"]), "invalid argument type")
    return lookup(path,name,args)


def mcp(path):
    initialized = False
    for line in sys.stdin:
        message_id = None
        try:
            request = json.loads(line)
            message_id = request.get("id")
            if message_id is None:
                continue
            require(request.get("jsonrpc") == "2.0", "JSON-RPC 2.0 required")
            method = request["method"]
            if method == "initialize":
                initialized = True
                result = {"protocolVersion":"2025-11-25","capabilities":{"tools":{}},
                          "serverInfo":{"name":"typeset-project-library","version":"1"}}
            elif method == "ping":
                result = {}
            elif not initialized:
                raise ValueError("initialize the session first")
            elif method == "tools/list":
                result = {"tools":[schema(name) for name in NAMES]}
            elif method == "tools/call":
                params = request["params"]
                try:
                    data = call(path, params["name"], params.get("arguments",{}))
                    result = {"content":[{"type":"text","text":json.dumps(data,ensure_ascii=False)}]}
                except (OSError, ValueError, KeyError, TypeError, AttributeError):
                    result = {"isError":True,"content":[{"type":"text","text":"Invalid request or project data unavailable."}]}
            else:
                print(json.dumps({"jsonrpc":"2.0","id":message_id,"error":{"code":-32601,"message":"Unknown method"}}),flush=True)
                continue
            reply = {"jsonrpc":"2.0","id":message_id,"result":result}
        except (KeyError, TypeError, ValueError, AttributeError):
            reply = {"jsonrpc":"2.0","id":message_id,"error":{"code":-32600,"message":"Invalid request"}}
        print(json.dumps(reply,ensure_ascii=False),flush=True)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("library",type=Path)
    p.add_argument("action",choices=["mcp","list","brief","search","read"])
    p.add_argument("--project")
    p.add_argument("--kind",choices=["claim","check","request","decision"])
    p.add_argument("--id")
    p.add_argument("--query")
    p.add_argument("--limit",type=int)
    args = p.parse_args()
    if args.action == "mcp":
        mcp(args.library)
    else:
        values = {k:v for k,v in vars(args).items() if k not in ("library","action") and v is not None}
        print(json.dumps(call(args.library,"project_"+args.action,values),ensure_ascii=False,indent=2))


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, TypeError, KeyError, AttributeError) as exc:
        sys.exit(f"typeset library: {exc}")
