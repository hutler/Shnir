#include "shnir.hpp"
#include <string>
int main(int argc,char **argv){
  if(argc!=4 || shnir_abi()!=1) return 1;
  shnir::Client sdk(argv[1],argv[2],"sample-06",true);
  if(!sdk || sdk.flush(0) || sdk.call(0)) return 2;
  if(!sdk.tag("language","cpp") || !sdk.breadcrumb("scene","start")) return 3;
  if(!sdk.game_field("map","map-003") || !sdk.game_field("rhi","null") || !sdk.game_field("gpu","unknown"))return 3;
  std::string tooLong(16385,'x');
  if(sdk.capture("Overflow",tooLong)) return 4;
  std::string mode(argv[3]);
  if(mode=="clean" || mode=="interrupted" || mode=="crash"){
    if(!sdk.start_session("qa"))return 8;
    if(mode=="clean"){
      if(!sdk.start_monitor("heartbeat") || !sdk.frame_us(16667) || !sdk.memory_mib("512","") ||
         !sdk.pause_monitor(true) || !sdk.pause_monitor(false))return 11;
      return sdk.end_session() && !sdk.frame_us(1)?0:9;
    }
    if(mode=="crash")return sdk.crash("SessionFault","offline")?0:10;
    return 0;
  }
  if(std::string(argv[3])=="deny") return sdk.revoke() && !sdk.capture("Error","ignored") ? 0:5;
  for(int i=0;i<10;i++) if(!sdk.capture("SampleError","token=private-probe")) return 6;
  return sdk.flush(1000)?0:7;
}
