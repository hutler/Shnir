#pragma once
#include "shnir.h"
#include <string_view>
namespace shnir {
inline shnir_text text(std::string_view s){return {s.data(),s.size()};}
class Client {
  shnir_client *ptr;
public:
  Client(std::string_view dir,std::string_view project,std::string_view build,bool consent)
    :ptr(shnir_abi()==1?shnir_init(text(dir),text(project),text(build),consent):nullptr){}
  Client(const Client&)=delete;
  Client& operator=(const Client&)=delete;
  ~Client(){shnir_shutdown(ptr);}
  explicit operator bool() const{return ptr!=nullptr;}
  bool call(uint32_t op,std::string_view a={},std::string_view b={},uint32_t ms=0) const {
    return ptr && shnir_call(ptr,op,text(a),text(b),ms)==0;
  }
  bool tag(std::string_view k,std::string_view v){return call(SHNIR_TAG,k,v);}
  bool game_field(std::string_view k,std::string_view v){return call(SHNIR_GAME_FIELD,k,v);}
  bool breadcrumb(std::string_view k,std::string_view v){return call(SHNIR_BREADCRUMB,k,v);}
  bool capture(std::string_view type,std::string_view message){return call(SHNIR_CAPTURE,type,message);}
  bool flush(uint32_t ms){return call(SHNIR_FLUSH,{},{},ms);}
  bool start_session(std::string_view channel){return call(SHNIR_START,channel);}
  // Generate a new 32-digit hex GUID for each game process. Share it with the native crash reporter.
  bool start_session(std::string_view channel,std::string_view guid){return call(SHNIR_START_WITH_ID,channel,guid);}
  bool end_session(){return call(SHNIR_END);}
  bool crash(std::string_view type,std::string_view message){return call(SHNIR_CRASH,type,message);}
  bool revoke(){return call(SHNIR_REVOKE);}
};
}
