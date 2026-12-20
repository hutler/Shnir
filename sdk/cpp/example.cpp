#include "shnir.hpp"
#include <string>
int main(int argc,char **argv){
  if(argc!=4 || shnir_abi()!=1) return 1;
  shnir::Client sdk(argv[1],argv[2],"sample-06",true);
  if(!sdk || sdk.flush(0) || sdk.call(0)) return 2;
  if(!sdk.tag("language","cpp") || !sdk.breadcrumb("scene","start")) return 3;
  std::string tooLong(16385,'x');
  if(sdk.capture("Overflow",tooLong)) return 4;
  if(std::string(argv[3])=="deny") return sdk.revoke() && !sdk.capture("Error","ignored") ? 0:5;
  for(int i=0;i<10;i++) if(!sdk.capture("SampleError","token=private-probe")) return 6;
  return sdk.flush(1000)?0:7;
}
