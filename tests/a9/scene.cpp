// Deterministic offscreen D3D11 test scene. Run control and instrumented as separate processes.
#define NOMINMAX
#include <windows.h>
#include <d3d11.h>
#include <d3dcompiler.h>
#include <dxgi1_6.h>
#include <psapi.h>
#include <wrl/client.h>
#include <algorithm>
#include <chrono>
#include <iostream>
#include <vector>
#include <string>
#ifdef MONITOR
#include "../../sdk/cpp/shnir.hpp"
#endif
using Microsoft::WRL::ComPtr;
using namespace std::chrono;
using Clock=steady_clock;
void ok(HRESULT hr) { if(FAILED(hr)){std::cerr<<"D3D error "<<std::hex<<hr; exit(2);} }
constexpr char source[]=R"(
cbuffer View:register(b0){float t;float3 pad;}
float4 vs(uint id:SV_VertexID):SV_Position {
 return float4(id==2?3:-1,id==1?3:-1,0,1);
}
float4 ps(float4 p:SV_Position):SV_Target {
 float2 uv=p.xy/float2(1280,720);
 float3 sky=lerp(float3(.06,.22,.46),float3(.84,.9,1),uv.y);
 [unroll] for(int i=1;i<=8;i++) {
   float x=uv.x*5+i*13.0+t*.00003*i;
   float h=.25+.074*i+.055*sin(x)+.035*sin(2.5*x)+.016*cos(8*x);
   if(uv.y>h)sky=lerp(float3(.51,.68,.77),float3(.02,.09,.13),i/8.);
 }
 return float4(sky,1);
})";
ComPtr<ID3DBlob> compile(const char* entry,const char* profile){
 ComPtr<ID3DBlob> b,err;
 ok(D3DCompile(source,sizeof(source)-1,nullptr,nullptr,nullptr,entry,profile,0,0,&b,&err));
 return b;
}
double p95(std::vector<double>& v){
 std::sort(v.begin(),v.end());return v[(95*v.size()+99)/100-1];
}
int main(int argc,char** argv){
 if(argc!=4)return 1;
 const int warm=atoi(argv[2]),duration=atoi(argv[3]);
 ComPtr<IDXGIFactory6> factory;
 ok(CreateDXGIFactory1(IID_PPV_ARGS(&factory)));
 ComPtr<IDXGIAdapter1> adapter;
 ok(factory->EnumAdapterByGpuPreference(0,DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,IID_PPV_ARGS(&adapter)));
 DXGI_ADAPTER_DESC1 desc{};ok(adapter->GetDesc1(&desc));
 LARGE_INTEGER version{};ok(adapter->CheckInterfaceSupport(__uuidof(IDXGIDevice),&version));
 ComPtr<ID3D11Device> device;ComPtr<ID3D11DeviceContext> ctx;
 ok(D3D11CreateDevice(adapter.Get(),D3D_DRIVER_TYPE_UNKNOWN,nullptr,0,nullptr,0,D3D11_SDK_VERSION,&device,nullptr,&ctx));
 D3D11_TEXTURE2D_DESC rt{};rt.Width=1280;rt.Height=720;rt.MipLevels=rt.ArraySize=rt.SampleDesc.Count=1;
 rt.Format=DXGI_FORMAT_R8G8B8A8_UNORM;rt.BindFlags=D3D11_BIND_RENDER_TARGET;
 ComPtr<ID3D11Texture2D> texture;ok(device->CreateTexture2D(&rt,nullptr,&texture));
 ComPtr<ID3D11RenderTargetView> view;ok(device->CreateRenderTargetView(texture.Get(),nullptr,&view));
 ctx->OMSetRenderTargets(1,view.GetAddressOf(),nullptr);
 D3D11_VIEWPORT viewport{0,0,1280,720,0,1};ctx->RSSetViewports(1,&viewport);
 auto vs=compile("vs","vs_5_0"),ps=compile("ps","ps_5_0");
 ComPtr<ID3D11VertexShader> vertex;ComPtr<ID3D11PixelShader> pixel;
 ok(device->CreateVertexShader(vs->GetBufferPointer(),vs->GetBufferSize(),nullptr,&vertex));
 ok(device->CreatePixelShader(ps->GetBufferPointer(),ps->GetBufferSize(),nullptr,&pixel));
 ctx->VSSetShader(vertex.Get(),nullptr,0);ctx->PSSetShader(pixel.Get(),nullptr,0);
 ctx->IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
 D3D11_BUFFER_DESC b{};b.ByteWidth=16;b.BindFlags=D3D11_BIND_CONSTANT_BUFFER;
 ComPtr<ID3D11Buffer> buffer;ok(device->CreateBuffer(&b,nullptr,&buffer));
 ctx->PSSetConstantBuffers(0,1,buffer.GetAddressOf());
 D3D11_QUERY_DESC query{D3D11_QUERY_EVENT,0};ComPtr<ID3D11Query> fence;
 ok(device->CreateQuery(&query,&fence));
 HANDLE timer=CreateWaitableTimerExW(nullptr,nullptr,CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,TIMER_ALL_ACCESS);
 if(!timer)return 3;
#ifdef MONITOR
 shnir::Client sdk(argv[1],"tide","a9",true);
 if(!sdk || !sdk.game_field("map","map-003") || !sdk.game_field("rhi","dx11") || !sdk.start_session("qa") || !sdk.start_monitor("session"))return 4;
#endif
 std::vector<double> frames,active;
 const auto start=Clock::now();auto last=start;
 for(unsigned n=0;last<start+seconds(warm+duration);++n){
  float constants[4]={float(n+17),0,0,0};
  ctx->UpdateSubresource(buffer.Get(),0,nullptr,constants,0,0);
  ctx->Draw(3,0);ctx->End(fence.Get());ctx->Flush();
  HRESULT hr;
  while((hr=ctx->GetData(fence.Get(),nullptr,0,0))==S_FALSE)SwitchToThread();
  ok(hr);
#ifdef MONITOR
  if(n%60==0){
   PROCESS_MEMORY_COUNTERS mem{};
   if(!GetProcessMemoryInfo(GetCurrentProcess(),&mem,sizeof(mem)) || !sdk.memory_mib(std::to_string(mem.WorkingSetSize>>20),""))return 5;
  }
#endif
  auto rendered=Clock::now();
  auto remaining=duration_cast<nanoseconds>(last+nanoseconds(16666667)-rendered).count();
  if(remaining>1000){
   LARGE_INTEGER due{};due.QuadPart=-remaining/100;
   if(!SetWaitableTimer(timer,&due,0,nullptr,nullptr,FALSE)||WaitForSingleObject(timer,2000)!=WAIT_OBJECT_0)return 6;
  }
  auto end=Clock::now();double us=std::chrono::duration<double,std::micro>(end-last).count();
#ifdef MONITOR
  if(!sdk.frame_us(static_cast<uint32_t>(us)))return 7;
#endif
  if(last>=start+seconds(warm)){frames.push_back(us);active.push_back(std::chrono::duration<double,std::micro>(rendered-last).count());}
  last=end;
 }
#ifdef MONITOR
 if(!sdk.end_session())return 8;
#endif
 PROCESS_MEMORY_COUNTERS mem{};
 if(!GetProcessMemoryInfo(GetCurrentProcess(),&mem,sizeof(mem))||frames.empty())return 9;
 char name[256]{};WideCharToMultiByte(CP_UTF8,0,desc.Description,-1,name,sizeof(name),nullptr,nullptr);
 std::cout<<"{\"adapter\":\""<<name<<"\",\"driver\":\""<<version.QuadPart<<"\",\"frames\":"<<frames.size()
 <<",\"frame_p95_us\":"<<p95(frames)<<",\"active_p95_us\":"<<p95(active)<<",\"peak_bytes\":"<<mem.PeakWorkingSetSize<<"}\n";
}
