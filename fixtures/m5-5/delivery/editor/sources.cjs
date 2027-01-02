'use strict';
// The editor and the trusted compiler share a closed list of public inputs.
// The two candidate blobs together carry the material compiled from M.
module.exports=name=>{
  if(name==='go')return {'go.mod':'module example.invalid/catalog\n\ngo 1.26.1\n',
    'main.go':'package main\nimport "net/http"\nfunc main(){panic(http.ListenAndServe("127.0.0.1:8200",http.HandlerFunc(search)))}\n',
    'search.go':'package main\nimport "net/http"\nfunc search(w http.ResponseWriter,r *http.Request){if r.URL.Path!="/books"{w.WriteHeader(404);return};if r.URL.Query().Get("title")==""{w.WriteHeader(400);return};w.Header().Set("Content-Type","application/json");w.Write([]byte("{\\"author\\":\\"Lee\\",\\"title\\":\\"Rivers\\"}"))}\n'};
  if(name==='typescript')return {'route.ts':'export function page(path:string):string{return path==="/catalog"?"目录\\r\\n\\"在线\\"\\\\😀":"404"}',
    'main.ts':'import {page} from "./route"; export const show=(path:string):string=>page(path);'};
  if(['csv-current_page','csv-all_filtered'].includes(name))
    return {columns:['title','status'],all:name==='csv-all_filtered',filter:'open'};
  throw Error('unknown sample');
};
