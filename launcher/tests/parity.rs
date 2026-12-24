use matcha_launcher::extras::*;
use matcha_launcher::{IconRef, Item, Provider, ProviderId, QueryCtx};
fn item(id:&str)->Item{Item{id:id.into(),title:"Ghostty".into(),subtitle:String::new(),provider:ProviderId::Apps,icon:IconRef::Generic,keywords:vec![],primary_action:"Open",pinned:false}}
#[test] fn alias_exact_wins(){let a=vec![Alias{keyword:"gt".into(),target_id:"app:ghostty".into()}];
 let h=alias_hit("gt",&a,&[item("app:ghostty")]).unwrap(); assert_eq!(h.base_score,1200);
 assert!(alias_hit("g",&a,&[item("app:ghostty")]).is_none());}
#[test] fn quicklink_encodes(){let l=Quicklink{name:"Maps".into(),template:"https://maps.example/?q={query}".into()};
 assert_eq!(l.expand("a b&c"),"https://maps.example/?q=a%20b%26c");}
#[test] fn snippet_placeholders_no_shell(){let s=Snippet{name:"Sig".into(),keyword:"sig".into(),body:"Hi {date} {cursor}end".into()};
 let (t,c)=s.expand("2026-12-24",""); assert_eq!(t,"Hi 2026-12-24 end"); assert_eq!(c,14);}
#[test] fn extras_and_fallback(){let p=ExtrasProvider{quicklinks:vec![Quicklink{name:"GitHub".into(),template:"https://github.com".into()}],snippets:vec![]};
 assert_eq!(p.query(&QueryCtx::new("git",(2026,12,24))).len(),1);
 assert_eq!(fallback_hits("xyz").len(),3); assert!(fallback_hits(" ").is_empty());}
