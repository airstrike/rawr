import re,sys
t=open(sys.argv[1],errors="replace").read()
for part in re.split(r"\n=== saved ",t)[1:]:
    name=part.split("\n")[0]; print("=====",name)
    for l in part.split("\n"):
        if "steps took:" in l or "within them:" in l:
            s=[(float(b),a) for a,b in re.findall(r"(?:: |, )([^,:]+?(?:: [^,:]+?)?) (\d+\.\d\d) s",l)]
            print("  total %.2f |"%sum(x for x,_ in s)," ; ".join(f"{a} {b:.2f}" for b,a in sorted(s,reverse=True)[:9] if b>=.04))
        elif re.search(r"kept .*missed|read its bodies again|joins the compile|not covered|holds no native|took effect|compiled the start|native|demand|in \d+\.\d s$",l) and "slot engine" not in l and "crate use" not in l: print("   ",l[:230])
        elif re.match(r"#\d+ (?!running)\w+",l): print("  ",l[:100])
